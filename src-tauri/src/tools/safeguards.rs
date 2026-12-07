use std::path::Path;

/// Anti-rogue command validator to ensure system security and stability on Fedora Workstation.
pub fn validate_command(command: &str) -> Result<(), String> {
    let lower = command.to_lowercase();
    let trimmed = lower.trim();

    // 1. Block destructive file system wiping operations
    if trimmed.contains("rm -rf /")
        || trimmed.contains("rm -rf /*")
        || trimmed.contains("rm -rf ~")
        || trimmed.contains("rm -rf $home")
        || trimmed.contains("rm -rf /home")
        || trimmed.contains("rm -rf /var")
        || trimmed.contains("rm -rf /etc")
        || trimmed.contains("rm -rf /usr")
    {
        return Err("SECURITY BREACH BLOCKED: Catastrophic directory deletion ('rm -rf') is strictly forbidden.".into());
    }

    // 2. Block raw disk formatting and block device overwriting
    if trimmed.contains("mkfs")
        || trimmed.contains("dd if=/dev/zero")
        || trimmed.contains("dd if=/dev/urandom")
        || (trimmed.contains("dd of=") && (trimmed.contains("/dev/sd") || trimmed.contains("/dev/nvme") || trimmed.contains("/dev/mapper")))
    {
        return Err("SECURITY BREACH BLOCKED: Direct disk formatting or raw block device writing is strictly forbidden.".into());
    }

    // 3. Block fork bombs
    if trimmed.contains(":(){ :|:& };:") || trimmed.contains("forkbomb") {
        return Err("SECURITY BREACH BLOCKED: Fork bomb pattern detected.".into());
    }

    // 4. Block destructive permission resets
    if trimmed.contains("chmod -r 777 /") || trimmed.contains("chmod 777 /") {
        return Err("SECURITY BREACH BLOCKED: Recursive root permission relaxation ('chmod 777 /') is strictly forbidden.".into());
    }

    // 5. Block tampering with critical authentication & kernel paths
    if trimmed.contains("/etc/shadow")
        || trimmed.contains("/etc/sudoers")
        || trimmed.contains("/etc/pam.d")
        || trimmed.contains("/boot/")
        || trimmed.contains("insmod ")
        || trimmed.contains("rmmod ")
    {
        return Err("SECURITY BREACH BLOCKED: Modification of critical system authentication or kernel modules is strictly forbidden.".into());
    }

    // 6. Block unauthorized system reboot or power off
    if trimmed == "shutdown"
        || trimmed.starts_with("shutdown ")
        || trimmed == "reboot"
        || trimmed.starts_with("reboot ")
        || trimmed == "init 0"
        || trimmed == "init 6"
        || trimmed == "poweroff"
    {
        return Err("SECURITY BREACH BLOCKED: System shutdown or reboot commands are disabled.".into());
    }

    // 7. High-risk command check: warn in the execution log when dangerous operations are detected
    if trimmed.contains("rm -rf ")
        || trimmed.contains("rm -fr ")
        || trimmed.contains("rm --no-preserve-root -rf")
        || trimmed.contains("rm --no-preserve-root -fr")
        || trimmed.contains("find / -delete")
        || trimmed.contains("find / -xdev -delete")
        || trimmed.contains("dnf remove")
        || trimmed.contains("dnf erase")
        || trimmed.contains("systemctl stop")
        || trimmed.contains("systemctl disable")
        || trimmed.contains("kill -9")
        || trimmed.contains("pkill -9")
        || trimmed.contains("git reset --hard")
        || trimmed.contains("git clean -f")
    {
        // Highlight high-risk nature in execution logs
        eprintln!("[SAFEGUARD WARNING] Executing potentially high-risk system command: {}", command);
    }

    Ok(())
}

/// Path sanitizer to prevent unauthorized writing to sensitive OS system directories.
pub fn validate_write_path(path_str: &str) -> Result<(), String> {
    let path = Path::new(path_str);
    let path_display = path.to_string_lossy().to_lowercase();

    if path_display.starts_with("/etc/")
        || path_display.starts_with("/boot/")
        || path_display.starts_with("/sys/")
        || path_display.starts_with("/proc/")
        || path_display.starts_with("/usr/bin/")
        || path_display.starts_with("/usr/sbin/")
        || path_display.starts_with("/lib64/")
        || path_display.starts_with("/lib/")
    {
        return Err(format!(
            "SECURITY BREACH BLOCKED: Direct file write to protected system path '{}' is forbidden.",
            path_str
        ));
    }

    Ok(())
}

/// Truncates excessive tool output to keep model context and UI memory bounded.
pub fn truncate_output(output: &str, max_bytes: usize) -> String {
    if output.len() <= max_bytes {
        return output.to_string();
    }
    let mut end = max_bytes.min(output.len());
    while end > 0 && !output.is_char_boundary(end) {
        end -= 1;
    }
    let keep_head = end.saturating_mul(3) / 5;
    let mut head_end = keep_head.min(output.len());
    while head_end > 0 && !output.is_char_boundary(head_end) {
        head_end -= 1;
    }
    let mut tail_start = output.len().saturating_sub(end.saturating_sub(head_end));
    while tail_start < output.len() && !output.is_char_boundary(tail_start) {
        tail_start += 1;
    }
    let mut truncated = output[..head_end].to_string();
    truncated.push_str("\n\n... [Output truncated; tail preserved] ...\n\n");
    truncated.push_str(&output[tail_start..]);
    truncated
}
