use anyhow::{anyhow, Result};
use argon2::{password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString}, Argon2};
use chrono::{DateTime, Utc};
use rand_core::OsRng;
use serde::{Deserialize, Serialize};
use surrealdb::{engine::local::Db, types::{RecordId, SurrealValue, ToSql}, Surreal};
use std::{collections::HashMap, sync::Mutex};

#[derive(Clone)]
pub struct Principal { pub id: RecordId, pub username: String, pub role: String }
#[derive(Default)]
pub struct AuthSessions(pub Mutex<HashMap<String, Principal>>);
#[derive(Clone, Serialize, Deserialize, SurrealValue)]
struct Account { id: Option<RecordId>, user_id: Option<i64>, admin_id: Option<i64>, username: String, password: String, created_at: Option<DateTime<Utc>>, preferences_json: Option<String>, user_type: Option<String>, is_suspended: Option<bool>, managed_by: Option<RecordId> }
#[derive(Serialize, Deserialize)]
pub struct PublicAccount { pub id: String, pub username: String, pub user_type: String, pub created_at: Option<DateTime<Utc>>, pub is_suspended: bool, pub preferences_json: Option<String> }
#[derive(Serialize, Deserialize)]
pub struct AuthResult { pub token: String, pub account: PublicAccount }
#[derive(Serialize, Deserialize, SurrealValue)]
struct ReminderRecord { id: Option<RecordId>, title: String, description: Option<String>, trigger_time: DateTime<Utc>, recurrence_rule: Option<String>, status: String, created_at: DateTime<Utc>, user_id: Option<RecordId>, embedding: Option<Vec<f64>> }
#[derive(Serialize, Deserialize)]
pub struct Reminder { pub id: Option<String>, pub title: String, pub description: Option<String>, pub trigger_time: DateTime<Utc>, pub recurrence_rule: Option<String>, pub status: String, pub created_at: DateTime<Utc>, pub user_id: Option<String> }
impl From<ReminderRecord> for Reminder { fn from(r: ReminderRecord) -> Self { Self { id: r.id.map(|id| id.to_sql()), title: r.title, description: r.description, trigger_time: r.trigger_time, recurrence_rule: r.recurrence_rule, status: r.status, created_at: r.created_at, user_id: r.user_id.map(|id| id.to_sql()) } } }
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReminderInput { pub title: String, pub description: Option<String>, pub trigger_time: DateTime<Utc>, pub recurrence_rule: Option<String> }

fn hash_password(password: &str) -> Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    Ok(Argon2::default().hash_password(password.as_bytes(), &salt).map_err(|e| anyhow!(e.to_string()))?.to_string())
}
fn verify_password(encoded: &str, password: &str) -> bool {
    PasswordHash::new(encoded).ok().is_some_and(|hash| Argon2::default().verify_password(password.as_bytes(), &hash).is_ok())
}
fn public_account(row: &Account) -> Result<PublicAccount> {
    Ok(PublicAccount { id: row.id.as_ref().ok_or_else(|| anyhow!("Account has no record ID"))?.to_sql(), username: row.username.clone(), user_type: row.user_type.clone().unwrap_or_else(|| "user".into()), created_at: row.created_at.clone(), is_suspended: row.is_suspended.unwrap_or(false), preferences_json: row.preferences_json.clone() })
}
pub async fn bootstrap_admin(db: &Surreal<Db>, username: &str, password: &str) -> Result<()> {
    let mut q = db.query("SELECT * FROM admin LIMIT 1").await?; let existing: Vec<Account> = q.take(0)?;
    if !existing.is_empty() { return Err(anyhow!("An administrator is already configured")); }
    validate_credentials(username, password)?;
    let mut uq = db.query("SELECT id FROM users WHERE username = $username LIMIT 1").bind(("username", username.trim().to_lowercase())).await?;
    let user_names: Vec<serde_json::Value> = uq.take(0)?;
    if !user_names.is_empty() { return Err(anyhow!("That username is already in use")); }
    let row = Account { id: None, user_id: None, admin_id: Some(Utc::now().timestamp_millis()), username: username.trim().to_lowercase(), password: hash_password(password)?, created_at: Some(Utc::now()), preferences_json: None, user_type: Some("admin".into()), is_suspended: Some(false), managed_by: None };
    let _: Option<Account> = db.create("admin").content(row).await?; Ok(())
}
pub async fn signup(db: &Surreal<Db>, username: &str, password: &str) -> Result<PublicAccount> {
    validate_credentials(username, password)?;
    let username = username.trim().to_lowercase();
    let mut q = db.query("SELECT * FROM users WHERE username = $username LIMIT 1").bind(("username", username.clone())).await?;
    let existing: Vec<Account> = q.take(0)?; if !existing.is_empty() { return Err(anyhow!("That username is already taken")); }
    let mut aq = db.query("SELECT id FROM admin WHERE username = $username LIMIT 1").bind(("username", username.clone())).await?;
    let admin_names: Vec<serde_json::Value> = aq.take(0)?; if !admin_names.is_empty() { return Err(anyhow!("That username is reserved for an administrator")); }
    let row = Account { id: None, user_id: Some(Utc::now().timestamp_millis()), admin_id: None, username, password: hash_password(password)?, created_at: Some(Utc::now()), preferences_json: Some("{}".into()), user_type: Some("user".into()), is_suspended: Some(false), managed_by: None };
    let created: Option<Account> = db.create("users").content(row).await?;
    let created = created.ok_or_else(|| anyhow!("Account creation returned no record"))?;
    if let Some(id) = created.id.clone() {
        // A Phase-2 local database may already contain chats before accounts existed.
        // Assign those legacy unowned chats to the first registered user rather than orphaning them.
        db.query("UPDATE chats SET user_id = $user WHERE user_id IS NONE; UPDATE tool_calls SET user_id = $user WHERE user_id IS NONE AND chat_id IN (SELECT VALUE id FROM chats WHERE user_id = $user);")
            .bind(("user", id)).await?.check()?;
    }
    public_account(&created)
}
fn validate_credentials(username: &str, password: &str) -> Result<()> {
    if username.trim().len() < 3 || username.trim().len() > 30 || !username.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') { return Err(anyhow!("Username must be 3–30 characters (letters, numbers, _ or -)")); }
    if password.len() < 10 { return Err(anyhow!("Password must be at least 10 characters")); }
    Ok(())
}
pub async fn login(db: &Surreal<Db>, sessions: &AuthSessions, username: &str, password: &str) -> Result<AuthResult> {
    let uname = username.trim().to_lowercase();
    let mut uq = db.query("SELECT * FROM users WHERE username = $username LIMIT 1").bind(("username", uname.clone())).await?;
    let users: Vec<Account> = uq.take(0)?;
    let (row, role) = if let Some(u) = users.into_iter().next() { (u, "user") } else {
        let mut aq = db.query("SELECT * FROM admin WHERE username = $username LIMIT 1").bind(("username", uname)).await?;
        let admins: Vec<Account> = aq.take(0)?; (admins.into_iter().next().ok_or_else(|| anyhow!("Invalid username or password"))?, "admin")
    };
    if !verify_password(&row.password, password) { return Err(anyhow!("Invalid username or password")); }
    if role == "user" && row.is_suspended.unwrap_or(false) { return Err(anyhow!("This account has been suspended. Contact an administrator.")); }
    let public = public_account(&Account { user_type: Some(role.into()), ..row.clone() })?;
    let token = format!("atlas-{}-{}", Utc::now().timestamp_nanos_opt().unwrap_or_default(), public.id.replace(':', "-"));
    sessions.0.lock().map_err(|_| anyhow!("Session store unavailable"))?.insert(token.clone(), Principal { id: row.id.ok_or_else(|| anyhow!("Account record missing ID"))?, username: row.username, role: role.into() });
    Ok(AuthResult { token, account: public })
}
pub fn principal(sessions: &AuthSessions, token: &str) -> Result<Principal> {
    sessions.0.lock().map_err(|_| anyhow!("Session store unavailable"))?.get(token).cloned().ok_or_else(|| anyhow!("Session expired. Please sign in again."))
}
pub fn logout(sessions: &AuthSessions, token: &str) { if let Ok(mut s) = sessions.0.lock() { s.remove(token); } }
pub fn revoke_user_sessions(sessions: &AuthSessions, id: &str) {
    if let Ok(mut s) = sessions.0.lock() {
        s.retain(|_, principal| principal.id.to_sql() != id);
    }
}

pub fn active_user_ids(sessions: &AuthSessions) -> Vec<RecordId> {
    sessions.0.lock().map(|sessions| sessions.values()
        .filter(|principal| principal.role == "user")
        .map(|principal| principal.id.clone())
        .collect()).unwrap_or_default()
}
pub async fn admin_exists(db: &Surreal<Db>) -> Result<bool> { let mut q = db.query("SELECT id FROM admin LIMIT 1").await?; let rows: Vec<serde_json::Value> = q.take(0)?; Ok(!rows.is_empty()) }
pub async fn speech_enabled(db: &Surreal<Db>, user: &RecordId) -> Result<bool> {
    let mut q = db.query("SELECT preferences_json FROM $user").bind(("user", user.clone())).await?;
    let rows: Vec<serde_json::Value> = q.take(0)?;
    let prefs_text = rows.first().and_then(|row| row.get("preferences_json")).and_then(|v| v.as_str());
    let enabled = prefs_text
        .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .and_then(|prefs| prefs.get("speak_responses").and_then(|v| v.as_bool()))
        .unwrap_or(true);
    Ok(enabled)
}

pub async fn list_users(db: &Surreal<Db>) -> Result<Vec<PublicAccount>> { let mut q = db.query("SELECT * FROM users ORDER BY created_at DESC").await?; let rows: Vec<Account> = q.take(0)?; rows.iter().map(public_account).collect() }
pub async fn set_user_suspended(db: &Surreal<Db>, id: &str, suspended: bool, admin_id: &RecordId) -> Result<()> { let rid = RecordId::parse_simple(id)?; let mut q = db.query("UPDATE $id SET is_suspended = $suspended, managed_by = $admin").bind(("id", rid)).bind(("suspended", suspended)).bind(("admin", admin_id.clone())).await?; q.check()?; Ok(()) }
pub async fn update_preferences(db: &Surreal<Db>, id: &RecordId, prefs: &str) -> Result<()> { let _: Option<Account> = db.update(id.clone()).merge(serde_json::json!({"preferences_json":prefs})).await?; Ok(()) }
pub async fn list_reminders(db: &Surreal<Db>, user: &RecordId) -> Result<Vec<Reminder>> { let mut q = db.query("SELECT * FROM reminders WHERE user_id = $user ORDER BY trigger_time ASC").bind(("user", user.clone())).await?; let rows: Vec<ReminderRecord> = q.take(0)?; Ok(rows.into_iter().map(Reminder::from).collect()) }
pub async fn create_reminder(db: &Surreal<Db>, user: &RecordId, input: ReminderInput) -> Result<Reminder> { if input.title.trim().is_empty() { return Err(anyhow!("Reminder title is required")); } let row = ReminderRecord { id: None, title: input.title.trim().to_string(), description: input.description, trigger_time: input.trigger_time, recurrence_rule: input.recurrence_rule, status: "pending".into(), created_at: Utc::now(), user_id: Some(user.clone()), embedding: None }; let created: Option<ReminderRecord> = db.create("reminders").content(row).await?; created.map(Reminder::from).ok_or_else(|| anyhow!("Reminder creation returned no record")) }
pub async fn find_reminder(db: &Surreal<Db>, user: &RecordId, id: &str) -> Result<Option<Reminder>> {
    let rid = RecordId::parse_simple(id)?;
    let mut q = db.query("SELECT * FROM reminders WHERE id = $id AND user_id = $user LIMIT 1")
        .bind(("id", rid)).bind(("user", user.clone())).await?;
    let rows: Vec<ReminderRecord> = q.take(0)?;
    Ok(rows.into_iter().next().map(Reminder::from))
}

pub async fn due_reminders_for_user(db: &Surreal<Db>, user: &RecordId, now: DateTime<Utc>) -> Result<Vec<Reminder>> {
    let mut q = db.query("SELECT * FROM reminders WHERE user_id = $user AND status = 'pending' AND trigger_time <= $now ORDER BY trigger_time ASC LIMIT 100")
        .bind(("user", user.clone())).bind(("now", now)).await?;
    let rows: Vec<ReminderRecord> = q.take(0)?;
    Ok(rows.into_iter().map(Reminder::from).collect())
}

pub async fn set_reminder_schedule_state(
    db: &Surreal<Db>, id: &str, status: &str, next_trigger: Option<DateTime<Utc>>,
) -> Result<()> {
    let rid = RecordId::parse_simple(id)?;
    let mut q = db.query("UPDATE $id SET status = $status, trigger_time = $trigger WHERE status = 'pending'")
        .bind(("id", rid)).bind(("status", status.to_string())).bind(("trigger", next_trigger)).await?;
    q.check()?;
    Ok(())
}

pub async fn update_reminder(db: &Surreal<Db>, user: &RecordId, id: &str, input: ReminderInput) -> Result<()> {
    if input.title.trim().is_empty() { return Err(anyhow!("Reminder title is required")); }
    let rid = RecordId::parse_simple(id)?;
    let mut q = db.query("UPDATE reminders SET title=$title, description=$description, trigger_time=$trigger_time, recurrence_rule=$recurrence_rule, status='pending' WHERE id=$id AND user_id=$user")
        .bind(("id",rid)).bind(("user",user.clone())).bind(("title",input.title.trim().to_string()))
        .bind(("description",input.description)).bind(("trigger_time",input.trigger_time))
        .bind(("recurrence_rule",input.recurrence_rule)).await?;
    q.check()?; Ok(())
}
pub async fn delete_reminder(db: &Surreal<Db>, user: &RecordId, id: &str) -> Result<()> { let rid=RecordId::parse_simple(id)?; let mut q=db.query("DELETE FROM reminders WHERE id=$id AND user_id=$user").bind(("id",rid)).bind(("user",user.clone())).await?; q.check()?; Ok(()) }
