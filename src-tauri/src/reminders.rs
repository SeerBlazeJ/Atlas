use chrono::{DateTime, Duration, Months, Utc};
use surrealdb::{engine::local::Db, Surreal};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;
use tokio::time::{sleep, Duration as TokioDuration};

use crate::database::users_db::{self, Reminder};

/// Polls the durable reminder table while Atlas is running (including while its window is
/// minimized). The DB is the source of truth; a one-shot reminder is marked notified after the
/// a native notification is attempted, and an in-app event is emitted regardless as a fallback.
pub fn start_scheduler(app: AppHandle, db: Surreal<Db>) {
    tauri::async_runtime::spawn(async move {
        loop {
            let active_users = {
                let sessions = app.state::<crate::database::users_db::AuthSessions>();
                crate::database::users_db::active_user_ids(&sessions)
            };
            for user_id in active_users {
                if let Err(error) = dispatch_due_reminders(&app, &db, &user_id).await {
                    eprintln!("[atlas] reminder scheduler: {error}");
                }
            }
            sleep(TokioDuration::from_secs(15)).await;
        }
    });
}

async fn dispatch_due_reminders(app: &AppHandle, db: &Surreal<Db>, user_id: &surrealdb::types::RecordId) -> Result<(), String> {
    let due = users_db::due_reminders_for_user(db, user_id, Utc::now()).await.map_err(|e| e.to_string())?;
    for reminder in due {
        let Some(id) = reminder.id.as_deref() else { continue; };
        let body = reminder.description.as_deref().filter(|s| !s.trim().is_empty())
            .unwrap_or("It's time for your reminder.");
        let notification_error = app.notification().builder()
            .title(format!("Atlas reminder: {}", reminder.title))
            .body(body)
            .show()
            .err();
        if let Some(error) = notification_error.as_ref() {
            eprintln!("[atlas] could not show native notification for '{}': {error}; using the in-app alert", reminder.title);
        }

        // Always emit the in-app fallback. The event is shown in the active Workspace even when
        // the operating system denies notifications; do not leave the due row pending and spam
        // the user with repeated notification attempts.
        let _ = app.emit("reminder-fired", serde_json::json!({
            "title": reminder.title.clone(),
            "description": reminder.description.clone(),
            "native_notification": notification_error.is_none(),
        }));

        let next = next_occurrence(&reminder, Utc::now());
        let (status, next_trigger) = match next {
            Some(next_time) => ("pending", Some(next_time)),
            None => ("notified", None),
        };
        users_db::set_reminder_schedule_state(db, id, status, next_trigger)
            .await.map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn next_occurrence(reminder: &Reminder, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let rule = reminder.recurrence_rule.as_deref()?.trim().to_ascii_lowercase();
    if rule.is_empty() { return None; }

    let step = if rule == "daily" || rule == "every day" {
        Some((Duration::days(1), 0u32))
    } else if rule == "weekly" || rule == "every week" {
        Some((Duration::weeks(1), 0u32))
    } else if rule == "monthly" || rule == "every month" {
        Some((Duration::zero(), 1u32))
    } else if rule == "yearly" || rule == "annually" || rule == "every year" {
        Some((Duration::zero(), 12u32))
    } else {
        parse_every_rule(&rule)
    }?;

    let (duration, months) = step;
    let mut next = reminder.trigger_time.clone();
    // Advance from the scheduled occurrence, not from notification time, to preserve cadence.
    for _ in 0..10000 {
        next = if months > 0 {
            next.checked_add_months(Months::new(months))?
        } else {
            next.checked_add_signed(duration)?
        };
        if next > now { return Some(next); }
    }
    None
}

fn parse_every_rule(rule: &str) -> Option<(Duration, u32)> {
    let words: Vec<&str> = rule.split_whitespace().collect();
    if words.len() != 3 || words[0] != "every" { return None; }
    let count = words[1].parse::<i64>().ok()?;
    if count <= 0 || count > 3650 { return None; }
    let unit = words[2].trim_end_matches('s');
    let duration = match unit {
        "minute" => Duration::minutes(count),
        "hour" => Duration::hours(count),
        "day" => Duration::days(count),
        "week" => Duration::weeks(count),
        "month" => return u32::try_from(count).ok().map(|m| (Duration::zero(), m)),
        _ => return None,
    };
    Some((duration, 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daily_reminders_advance_until_future() {
        let trigger = Utc::now() - Duration::days(3);
        let reminder = Reminder { id: None, title: "test".into(), description: None,
            trigger_time: trigger, recurrence_rule: Some("daily".into()), status: "pending".into(),
            created_at: trigger, user_id: None };
        let next = next_occurrence(&reminder, Utc::now()).unwrap();
        assert!(next > Utc::now());
        assert!((next - Utc::now()).num_hours() <= 24);
    }

    #[test]
    fn unknown_recurrence_is_one_shot() {
        let now = Utc::now();
        let reminder = Reminder { id: None, title: "test".into(), description: None,
            trigger_time: now - Duration::seconds(1), recurrence_rule: Some("every monday".into()),
            status: "pending".into(), created_at: now, user_id: None };
        assert!(next_occurrence(&reminder, now).is_none());
    }
}
