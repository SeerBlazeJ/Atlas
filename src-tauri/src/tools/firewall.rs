// firewall.rs - exposes firewall_manager_advanced.sh as an Atlas tool.
use rig::tool::{Tool, ToolContext};
use serde::{Deserialize, Serialize};
use std::{env, fmt, path::PathBuf, process::Command};

#[derive(Debug)]
pub struct StringError(pub String);
impl fmt::Display for StringError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}
impl std::error::Error for StringError {}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct FirewallArgs {
    pub action: String, // status | allow | deny | ban | ...
    #[serde(default)]
    pub port: Option<String>, // "8080/tcp"
    #[serde(default)]
    pub ip: Option<String>, // "203.0.113.66"
    #[serde(default)]
    pub rate: Option<u8>, // new conns/min for ratelimit
}

pub struct FirewallTool;

fn resolve_script_path() -> PathBuf {
    if let Ok(res_dir) = env::var("TAURI_RESOURCE_DIR") {
        let candidate = PathBuf::from(res_dir).join("firewall_manager_advanced.sh");
        if candidate.exists() {
            return candidate;
        }
    }

    let manifest_dir = env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".to_string());
    let candidate = PathBuf::from(&manifest_dir)
        .join("src")
        .join("tools")
        .join("firewall_manager_advanced.sh");
    if candidate.exists() {
        return candidate;
    }

    PathBuf::from("src/tools/firewall_manager_advanced.sh")
}

impl FirewallTool {
    pub async fn run(&self, args: FirewallArgs) -> Result<String, StringError> {
        let script = resolve_script_path();
        if !script.exists() {
            return Err(StringError(format!(
                "Firewall script not found at: {}",
                script.display()
            )));
        }

        let read_only_actions = [
            "status", "list", "logs", "banlist", "report", "help", "watch",
        ];
        let is_readonly = read_only_actions
            .iter()
            .any(|a| args.action.eq_ignore_ascii_case(a));

        let mut tried_strategies: Vec<String> = Vec::new();

        // --- Strategy A: passwordless sudo ------------------------------------
        {
            let mut cmd = Command::new("sudo");
            cmd.arg("-n")
                .arg("bash")
                .arg(&script)
                .arg(&args.action)
                .env("FM_ALLOW_NON_ROOT", "0");
            if let Some(p) = &args.port {
                cmd.arg(p);
            }
            if let Some(ip) = &args.ip {
                cmd.arg(ip);
            }
            if let Some(r) = args.rate {
                cmd.arg(r.to_string());
            }

            match cmd.output() {
                Ok(out) if out.status.success() => {
                    return extract_json(&out.stdout, &out.stderr);
                }
                Ok(out) => {
                    let stderr = String::from_utf8_lossy(&out.stderr);
                    tried_strategies.push(format!("sudo -n: {}", stderr.trim()));
                }
                Err(e) => {
                    tried_strategies.push(format!("sudo -n exec failed: {e}"));
                }
            }
        }

        // --- Strategy B: no sudo, user-space fallback -------------------------
        if is_readonly {
            let mut cmd = Command::new("bash");
            cmd.arg(&script)
                .arg(&args.action)
                .env("FM_ALLOW_NON_ROOT", "1");
            if let Some(p) = &args.port {
                cmd.arg(p);
            }
            if let Some(ip) = &args.ip {
                cmd.arg(ip);
            }
            if let Some(r) = args.rate {
                cmd.arg(r.to_string());
            }

            match cmd.output() {
                Ok(out) if out.status.success() => {
                    return extract_json(&out.stdout, &out.stderr);
                }
                Ok(out) => {
                    let stderr = String::from_utf8_lossy(&out.stderr);
                    let stdout = String::from_utf8_lossy(&out.stdout);
                    tried_strategies.push(format!(
                        "non-root bash: status={} stderr='{}' stdout='{}'",
                        out.status,
                        stderr.trim(),
                        stdout.trim().chars().take(200).collect::<String>()
                    ));
                }
                Err(e) => {
                    tried_strategies.push(format!("non-root bash exec failed: {e}"));
                }
            }
        }

        let msg = if is_readonly {
            format!(
                "firewall_manager: could not run '{}' (readonly mode).\n\
                 Attempted:\n  - {}\n\
                 The script path was: {}\n\
                 Either configure passwordless sudo for firewall-cmd / ufw / iptables,\n\
                 or make sure the shell script is executable (`chmod +x {}`).",
                args.action,
                tried_strategies.join("\n  - "),
                script.display(),
                script.display()
            )
        } else {
            format!(
                "firewall_manager: action '{}' requires root privileges but passwordless sudo is not configured.\n\
                 Attempted:\n  - {}\n\
                 To fix this, add a NOPASSWD entry in /etc/sudoers.d/ for your user covering\n\
                 firewall-cmd / ufw / nft / iptables, or run the command manually with sudo.",
                args.action,
                tried_strategies.join("\n  - ")
            )
        };
        Err(StringError(msg))
    }
}

fn extract_json(stdout: &[u8], stderr: &[u8]) -> Result<String, StringError> {
    let stdout_str = String::from_utf8_lossy(stdout);
    let json = stdout_str
        .lines()
        .rev()
        .find(|l| l.trim_start().starts_with('{'));
    match json {
        Some(j) => Ok(j.to_string()),
        None => {
            let stderr_str = String::from_utf8_lossy(stderr);
            Err(StringError(format!(
                "No JSON payload from firewall_manager.\n\
                 last stdout lines:\n{}\n\
                 stderr:\n{}",
                stdout_str
                    .lines()
                    .rev()
                    .take(5)
                    .collect::<Vec<_>>()
                    .join("\n"),
                stderr_str.trim()
            )))
        }
    }
}

impl Tool for FirewallTool {
    const NAME: &'static str = "firewall_manager";

    type Error = StringError;
    type Args = FirewallArgs;
    type Output = String;

    async fn call(
        &self,
        _context: &mut ToolContext,
        args: Self::Args,
    ) -> Result<Self::Output, Self::Error> {
        self.run(args).await
    }

    fn description(&self) -> String {
        "Manage the host firewall: check status, allow or deny ports, ban or \
         unban malicious IPs, rate-limit brute-forced services, back up rules \
         and produce a security posture report. Only use for defensive \
         operations explicitly requested by the user."
            .to_string()
    }

    fn parameters(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "description": "One of: status, list, allow, deny, ban, unban, \
                                    banlist, ratelimit, unratelimit, backup, \
                                    restore, report, watch, logs."
                },
                "port": {
                    "type": "string",
                    "description": "PORT[/tcp|udp], e.g. 8080/tcp (allow/deny/ratelimit)."
                },
                "ip": {
                    "type": "string",
                    "description": "IPv4 or IPv6 address (ban/unban)."
                },
                "rate": {
                    "type": "integer",
                    "description": "New connections per minute for ratelimit. Default 6."
                }
            },
            "required": ["action"]
        })
    }
}