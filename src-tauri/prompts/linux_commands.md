# Essential Linux Command Reference for a Linux device

Below is a curated reference of standard Linux commands with concise 1-line descriptions.

## Package Management & System Info
- `apt update && apt list --upgradable`: Check for available software updates on Debian/Ubuntu.
- `apt search <pkg>`: Search for packages in Debian/Ubuntu repositories.
- `apt install -y <pkg>`: Install software package using the APT package manager.
- `dpkg -l`: List all installed DEB packages on the system.
- `pacman -Sy && pacman -Qu`: Check for available software updates on Arch Linux (or checkupdates if pacman-contrib is installed).
- `pacman -Ss <pkg>`: Search for packages in Arch repositories.
- `pacman -S --noconfirm <pkg>`: Install software package using the Pacman package manager.
- `pacman -Q`: List all installed packages on the system.
- `dnf check-update`: Check for available software updates on Fedora.
- `dnf search <pkg>`: Search for packages in Fedora repositories.
- `dnf install <pkg>`: Install software package using DNF package manager.
- `rpm -qa`: List all installed RPM packages on the system.
- `flatpak list`: List installed Flatpak applications.
- `uname -a`: Display system kernel, architecture, and hostname details.
- `hostnamectl`: View or edit system hostname and OS version details.
- `fastfetch` / `neofetch`: Print system specs and OS hardware overview.

## Process & Resource Management
- `ps aux`: List all running processes with user, CPU, and memory metrics.
- `top` / `htop`: Interactive real-time process monitor for CPU and RAM usage.
- `pgrep <name>`: Find process IDs matching a program name.
- `pkill <name>`: Send termination signal to processes matching name.
- `kill -9 <pid>`: Forcefully terminate a specific process ID.
- `free -h`: Display total, used, and available RAM and swap space.
- `uptime`: Show system running time, active users, and load averages.

## File System & Storage
- `ls -la`: List directory contents including hidden files with permissions and sizes.
- `df -h`: Display disk space usage across mounted file systems.
- `du -sh <path>`: Calculate total disk space used by a directory or file.
- `find <path> -name "<pattern>"`: Locate files matching name patterns recursively.
- `grep -rn "<text>" <path>`: Search recursively for text patterns inside files.
- `tar -czvf archive.tar.gz <dir>`: Create a compressed gzip tar archive.
- `tar -xzvf archive.tar.gz`: Extract a compressed gzip tar archive.
- `chmod +x <file>`: Make a file executable.
- `chown <user>:<group> <file>`: Change file owner and group permissions.

## Networking & Security
- `ip addr`: Show network interfaces and assigned IP addresses.
- `ping -c 4 <host>`: Check network connectivity to a host or IP.
- `ss -tulpn`: List listening TCP/UDP network ports and associated processes.
- `curl -I <url>`: Fetch HTTP response headers for a URL.
- `nmcli device status`: View NetworkManager interface statuses.
- `firewall-cmd --state`: Check firewalld active daemon status.
- `firewall-cmd --list-all`: View active firewall rules, ports, and services.

## System Services & Logs
- `systemctl status <service>`: View active state and logs of a systemd service.
- `systemctl start <service>`: Enable and start a systemd service.
- `systemctl stop <service>`: Stop a running systemd service.
- `journalctl -xe -u <service>`: Tail detailed systemd error logs for a service.
- `dmesg -T`: Display kernel ring buffer logs with timestamps.
