#!/usr/bin/env bash
#=============================================================================
#  Firewall Manager (firewall_manager.sh) - v2.0.1
#=============================================================================
set -euo pipefail

TOOL_NAME="firewall_manager"
TOOL_VERSION="2.0.1"
BACKEND="unknown"

_COMMON_SH="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/../common.sh"
if [[ -f "$_COMMON_SH" ]]; then
    # shellcheck source=/dev/null
    source "$_COMMON_SH"
else
    die() { echo "FATAL: $*" >&2; exit 1; }
    json_escape() {
        local s="${1-}"; s=${s//\\/\\\\}; s=${s//\"/\\\"}
        s=${s//$'\r'/\\r}; s=${s//$'\n'/\\n}; s=${s//$'\t'/\\t}
        printf '%s' "$s"
    }
    json_ok() { echo "${1-}"; }
fi

_USER_STATE=0; [[ -v FM_STATE_DIR ]] && _USER_STATE=1 || true
_USER_LOG=0;   [[ -v FM_LOG_FILE ]]   && _USER_LOG=1 || true
FM_LOG_FILE="${FM_LOG_FILE:-/var/log/${TOOL_NAME}.log}"
FM_STATE_DIR="${FM_STATE_DIR:-/var/lib/${TOOL_NAME}}"
if [[ $EUID -ne 0 && ! -w /var/lib ]]; then
    if (( ! _USER_STATE )); then FM_STATE_DIR="${HOME}/.local/state/${TOOL_NAME}"; fi
    if (( ! _USER_LOG )); then FM_LOG_FILE="${FM_STATE_DIR}/${TOOL_NAME}.log"; fi
fi
FM_BAN_FILE="${FM_STATE_DIR}/bans.list"
FM_RATE_FILE="${FM_STATE_DIR}/ratelimits.list"
FM_ALLOW_FILE="${FM_STATE_DIR}/allows.list"
FM_BACKUP_DIR="${FM_STATE_DIR}/backups"
FM_BAN_TTL_HOURS="${FM_BAN_TTL_HOURS:-24}"
FM_SCAN_THRESHOLD="${FM_SCAN_THRESHOLD:-8}"

ensure_dirs() { 
    mkdir -p "$FM_STATE_DIR" "$FM_BACKUP_DIR" "$(dirname "$FM_LOG_FILE")" 2>/dev/null || true; 
}

log_action() {
    local status="$1"; shift
    local line="[$(date '+%Y-%m-%d %H:%M:%S')] [$status] [${action:-none}] $*"
    ensure_dirs
    if [[ -w "$FM_LOG_FILE" || -w "$(dirname "$FM_LOG_FILE")" ]]; then
        echo "$line" >> "$FM_LOG_FILE" 2>/dev/null || true
    fi
    echo "$line"
}

require_root() {
    if [[ $EUID -ne 0 && "${FM_ALLOW_NON_ROOT:-0}" != "1" ]]; then
        die "firewall_manager must run as root; try: sudo $0 $* (or set FM_ALLOW_NON_ROOT=1 for dry testing)"
    fi
}

normalize_port_spec() {
    local spec="$1"
    [[ "$spec" =~ ^[0-9]{1,5}(/(tcp|udp|TCP|UDP))?$ ]] \
        || die "Invalid port spec '$spec' (expected PORT[/tcp|udp], e.g. 8080/tcp)"
    local port="${spec%%/*}" proto="tcp"
    if [[ "$spec" == */* ]]; then proto="${spec##*/}"; fi
    proto="${proto,,}"
    port=$((10#$port))
    (( port >= 1 && port <= 65535 )) || die "Port out of range: $port"
    echo "${port}/${proto}"
}

validate_ip() {
    local ip="$1"
    local v4='^((25[0-5]|2[0-4][0-9]|1?[0-9]?[0-9])\.){3}(25[0-5]|2[0-4][0-9]|1?[0-9]?[0-9])$'
    if [[ "$ip" =~ $v4 ]]; then return 0; fi
    if [[ "$ip" == *":"* && "$ip" =~ ^[0-9a-fA-F:]{2,45}$ ]]; then return 0; fi
    die "Invalid IP address: '$ip'"
}

detect_backend() {
    local order=(firewalld ufw nftables iptables)
    [[ -n "${FM_FORCE_BACKEND:-}" ]] && order=("$FM_FORCE_BACKEND")
    local b
    for b in "${order[@]}"; do
        case "$b" in
            firewalld) command -v firewall-cmd >/dev/null 2>&1 && { BACKEND=firewalld; return 0; } ;;
            ufw)       command -v ufw          >/dev/null 2>&1 && { BACKEND=ufw;       return 0; } ;;
            nftables)  command -v nft          >/dev/null 2>&1 && { BACKEND=nftables;  return 0; } ;;
            iptables)  command -v iptables     >/dev/null 2>&1 && { BACKEND=iptables;  return 0; } ;;
            *) die "Unknown FM_FORCE_BACKEND '$b'" ;;
        esac
    done
    die "No supported firewall backend found (tried: firewalld, ufw, nftables, iptables)"
}

fw_status_text() {
    case "$BACKEND" in
        firewalld) firewall-cmd --state 2>/dev/null || echo "firewalld: access restricted"; firewall-cmd --list-all 2>/dev/null || true ;;
        ufw)       ufw status verbose 2>/dev/null || echo "ufw: access restricted" ;;
        nftables)  nft list ruleset 2>/dev/null || echo "nftables: access restricted" ;;
        iptables)  iptables -L INPUT -n -v --line-numbers 2>/dev/null || echo "iptables: access restricted" ;;
    esac
}

fw_list_text() {
    case "$BACKEND" in
        firewalld) firewall-cmd --list-all 2>/dev/null || true ;;
        ufw)       ufw status numbered 2>/dev/null || true ;;
        nftables)  nft list table inet fm_shield 2>/dev/null || echo "(fm_shield table empty or restricted)" ;;
        iptables)  iptables -S 2>/dev/null || true ;;
    esac
}

fw_allow_port() {
    local spec="$1" port="${1%%/*}" proto="${1##*/}"
    case "$BACKEND" in
        firewalld) firewall-cmd --permanent --add-port="$spec" >/dev/null; firewall-cmd --reload >/dev/null ;;
        ufw)       ufw allow "$spec" >/dev/null ;;
        nftables)  ensure_shield
                   nft add rule inet fm_shield input "$proto" dport "$port" accept ;;
        iptables)  iptables -C INPUT -p "$proto" --dport "$port" -j ACCEPT 2>/dev/null \
                       || iptables -I INPUT -p "$proto" --dport "$port" -j ACCEPT ;;
    esac
}

fw_deny_port() {
    local spec="$1" port="${1%%/*}" proto="${1##*/}"
    case "$BACKEND" in
        firewalld) firewall-cmd --permanent --remove-port="$spec" >/dev/null 2>&1 || true
                   firewall-cmd --permanent --add-rich-rule="rule port port=\"$port\" protocol=\"$proto\" drop" >/dev/null
                   firewall-cmd --reload >/dev/null ;;
        ufw)       ufw delete allow "$spec" >/dev/null 2>&1 || true
                   ufw deny "$spec" >/dev/null ;;
        nftables)  ensure_shield
                   nft insert rule inet fm_shield input "$proto" dport "$port" drop ;;
        iptables)  while iptables -C INPUT -p "$proto" --dport "$port" -j ACCEPT 2>/dev/null; do
                       iptables -D INPUT -p "$proto" --dport "$port" -j ACCEPT
                   done
                   iptables -C INPUT -p "$proto" --dport "$port" -j DROP 2>/dev/null \
                       || iptables -I INPUT 1 -p "$proto" --dport "$port" -j DROP ;;
    esac
}

fw_ban_ip() {
    local ip="$1"
    case "$BACKEND" in
        firewalld) firewall-cmd --permanent --add-rich-rule="rule family=\"ipv4\" source address=\"$ip\" drop" >/dev/null
                   firewall-cmd --reload >/dev/null ;;
        ufw)       ufw insert 1 deny from "$ip" >/dev/null ;;
        nftables)  ensure_shield
                   nft add element inet fm_shield blacklist "{ $ip }" 2>/dev/null \
                       || nft add element inet fm_shield blacklist "{ $ip }" ;;
        iptables)  iptables -C INPUT -s "$ip" -j DROP 2>/dev/null \
                       || iptables -I INPUT 1 -s "$ip" -j DROP -m comment --comment "fm:ban" ;;
    esac
}

fw_unban_ip() {
    local ip="$1"
    case "$BACKEND" in
        firewalld) firewall-cmd --permanent --remove-rich-rule="rule family=\"ipv4\" source address=\"$ip\" drop" >/dev/null 2>&1 || true
                   firewall-cmd --reload >/dev/null ;;
        ufw)       ufw delete deny from "$ip" >/dev/null 2>&1 || true ;;
        nftables)  nft delete element inet fm_shield blacklist "{ $ip }" 2>/dev/null || true ;;
        iptables)  while iptables -C INPUT -s "$ip" -j DROP 2>/dev/null; do
                       iptables -D INPUT -s "$ip" -j DROP
                   done ;;
    esac
}

fw_ratelimit_port() {
    local spec="$1" rate="$2" port="${1%%/*}" proto="${1##*/}"
    case "$BACKEND" in
        firewalld)
            firewall-cmd --permanent --add-rich-rule="rule port port=\"$port\" protocol=\"$proto\" limit value=\"$rate/m\" accept" >/dev/null
            firewall-cmd --permanent --add-rich-rule="rule port port=\"$port\" protocol=\"$proto\" drop" >/dev/null
            firewall-cmd --reload >/dev/null ;;
        ufw)       ufw limit "$spec" >/dev/null ;;
        nftables)  ensure_shield
                   nft insert rule inet fm_shield input "$proto" dport "$port" ct state new limit rate over "$rate"/minute drop ;;
        iptables)
            local setname="fm_${proto}_${port}"
            iptables -C INPUT -p "$proto" --dport "$port" -m conntrack --ctstate NEW \
                -m recent --update --seconds 60 --hitcount $((rate + 1)) --name "$setname" \
                -j DROP 2>/dev/null || \
            iptables -I INPUT 1 -p "$proto" --dport "$port" -m conntrack --ctstate NEW \
                -m recent --update --seconds 60 --hitcount $((rate + 1)) --name "$setname" -j DROP
            iptables -C INPUT -p "$proto" --dport "$port" -m conntrack --ctstate NEW \
                -m recent --set --name "$setname" 2>/dev/null || \
            iptables -I INPUT 1 -p "$proto" --dport "$port" -m conntrack --ctstate NEW \
                -m recent --set --name "$setname" ;;
    esac
}

fw_unratelimit_port() {
    local spec="$1" rate="${2:-6}" port="${1%%/*}" proto="${1##*/}"
    case "$BACKEND" in
        firewalld)
            firewall-cmd --permanent --remove-rich-rule="rule port port=\"$port\" protocol=\"$proto\" limit value=\"$rate/m\" accept" >/dev/null 2>&1 || true
            firewall-cmd --permanent --remove-rich-rule="rule port port=\"$port\" protocol=\"$proto\" drop" >/dev/null 2>&1 || true
            firewall-cmd --reload >/dev/null ;;
        ufw)       ufw delete limit "$spec" >/dev/null 2>&1 || true ;;
        nftables)  nft -a list chain inet fm_shield input 2>/dev/null \
                     | awk -v p="$port" -v pr="$proto" '$0 ~ (pr " dport " p " ") \
                         { match($0, /handle [0-9]+/); print substr($0, RSTART+7, RLENGTH-7) }' \
                     | while read -r h; do nft delete rule inet fm_shield input handle "$h"; done ;;
        iptables)
            local setname="fm_${proto}_${port}"
            iptables -D INPUT -p "$proto" --dport "$port" -m conntrack --ctstate NEW \
                -m recent --set --name "$setname" 2>/dev/null || true
            iptables -D INPUT -p "$proto" --dport "$port" -m conntrack --ctstate NEW \
                -m recent --update --seconds 60 --hitcount $((rate + 1)) --name "$setname" \
                -j DROP 2>/dev/null || true ;;
    esac
}

ensure_shield() {
    nft list table inet fm_shield >/dev/null 2>&1 && return 0
    nft add table inet fm_shield
    nft add set inet fm_shield blacklist '{ type ipv4_addr; flags interval; }'
    nft add chain inet fm_shield input '{ type filter hook input priority -10; policy accept; }'
    nft add rule inet fm_shield input ip saddr @blacklist drop
}

record_ban() {
    ensure_dirs
    if [[ -w "$FM_STATE_DIR" || -w "$FM_BAN_FILE" ]]; then
        echo "$(date +%s)|$1|${2:-manual ban}" >> "$FM_BAN_FILE" 2>/dev/null || true
    fi
}

record_unban() {
    ensure_dirs
    [[ -f "$FM_BAN_FILE" ]] || return 0
    if [[ -w "$FM_STATE_DIR" ]]; then
        awk -F'|' -v ip="$1" '$2 != ip' "$FM_BAN_FILE" > "${FM_BAN_FILE}.tmp" 2>/dev/null || true
        mv "${FM_BAN_FILE}.tmp" "$FM_BAN_FILE" 2>/dev/null || true
    fi
}

record_rate() {
    ensure_dirs
    if [[ -w "$FM_STATE_DIR" || -w "$FM_RATE_FILE" ]]; then
        echo "$(date +%s)|$1|$2" >> "$FM_RATE_FILE" 2>/dev/null || true
    fi
}

record_unrate() {
    ensure_dirs
    [[ -f "$FM_RATE_FILE" ]] || return 0
    if [[ -w "$FM_STATE_DIR" ]]; then
        awk -F'|' -v s="$1" '$2 != s' "$FM_RATE_FILE" > "${FM_RATE_FILE}.tmp" 2>/dev/null || true
        mv "${FM_RATE_FILE}.tmp" "$FM_RATE_FILE" 2>/dev/null || true
    fi
}

record_allow() {
    ensure_dirs
    if [[ -w "$FM_STATE_DIR" || -w "$FM_ALLOW_FILE" ]]; then
        echo "$(date +%s)|$1|$2" >> "$FM_ALLOW_FILE" 2>/dev/null || true
    fi
}

lookup_rate() {
    local r=0
    [[ -f "$FM_RATE_FILE" ]] && r=$(awk -F'|' -v s="$1" '$2 == s { r = $3 } END { print r + 0 }' "$FM_RATE_FILE")
    echo "$r"
}

cmd_status() {
    require_root "$action"
    echo "== Firewall status (${BACKEND}) =="
    fw_status_text
    log_action INFO "status checked via ${BACKEND}"
    json_ok "{\"backend\":\"${BACKEND}\",\"action\":\"status\",\"ok\":true}"
}

cmd_list() {
    require_root "$action"
    echo "== Active rules (${BACKEND}) =="
    fw_list_text
    log_action INFO "rules listed via ${BACKEND}"
    json_ok "{\"backend\":\"${BACKEND}\",\"action\":\"list\",\"ok\":true}"
}

cmd_allow() {
    require_root "$action"
    local spec; spec="$(normalize_port_spec "${1:-}")"
    echo "[allow] opening ${spec} via ${BACKEND}"
    fw_allow_port "$spec"
    record_allow "$spec" allow
    log_action ALLOW "${spec} opened"
    json_ok "{\"backend\":\"${BACKEND}\",\"action\":\"allow\",\"port\":\"${spec}\",\"ok\":true}"
}

cmd_deny() {
    require_root "$action"
    local spec; spec="$(normalize_port_spec "${1:-}")"
    echo "[deny] closing ${spec} via ${BACKEND}"
    fw_deny_port "$spec"
    record_allow "$spec" deny
    log_action DENY "${spec} closed"
    json_ok "{\"backend\":\"${BACKEND}\",\"action\":\"deny\",\"port\":\"${spec}\",\"ok\":true}"
}

cmd_ban() {
    require_root "$action"
    local ip="${1:-}" reason="${2:-manual ban by Atlas}"
    validate_ip "$ip"
    echo "[ban] blacklisting ${ip} (${reason})"
    fw_ban_ip "$ip"
    record_ban "$ip" "$reason"
    log_action BAN "${ip} banned: ${reason}"
    json_ok "{\"backend\":\"${BACKEND}\",\"action\":\"ban\",\"ip\":\"$(json_escape "$ip")\",\"reason\":\"$(json_escape "$reason")\",\"ok\":true}"
}

cmd_unban() {
    require_root "$action"
    local ip="${1:-}"
    validate_ip "$ip"
    echo "[unban] removing ${ip} from blacklist"
    fw_unban_ip "$ip"
    record_unban "$ip"
    log_action UNBAN "${ip} unbanned"
    json_ok "{\"backend\":\"${BACKEND}\",\"action\":\"unban\",\"ip\":\"$(json_escape "$ip")\",\"ok\":true}"
}

cmd_banlist() {
    ensure_dirs
    local now expiry ts ip reason kept=0 expired=0
    now=$(date +%s)
    expiry=$(( now - FM_BAN_TTL_HOURS * 3600 ))
    echo "== Banned IPs (TTL ${FM_BAN_TTL_HOURS}h) =="
    if [[ ! -s "$FM_BAN_FILE" ]]; then
        echo "(none)"
    else
        while IFS='|' read -r ts ip reason; do
            [[ "${ts:-}" =~ ^[0-9]+$ ]] || continue
            if (( ts < expiry )); then
                echo "  [expired] ${ip} banned at $(date -d "@${ts}" '+%F %T' 2>/dev/null || echo "@${ts}")"
                if [[ $EUID -eq 0 || "${FM_ALLOW_NON_ROOT:-0}" == "1" ]]; then
                    fw_unban_ip "$ip"; expired=$((expired + 1))
                fi
            else
                echo "  ${ip}  since $(date -d "@${ts}" '+%F %T' 2>/dev/null || echo "@${ts}")  (${reason})"
                kept=$((kept + 1))
            fi
        done < "$FM_BAN_FILE"
        if (( expired > 0 )) && [[ -w "$FM_STATE_DIR" ]]; then
            awk -F'|' -v cut="$expiry" '$1 !~ /^[0-9]+$/ || $1 >= cut' "$FM_BAN_FILE" \
                > "${FM_BAN_FILE}.tmp" 2>/dev/null && mv "${FM_BAN_FILE}.tmp" "$FM_BAN_FILE" 2>/dev/null || true
        fi
    fi
    log_action INFO "banlist shown: ${kept} active"
    json_ok "{\"backend\":\"${BACKEND}\",\"action\":\"banlist\",\"active\":${kept},\"expired\":${expired},\"ok\":true}"
}

cmd_ratelimit() {
    require_root "$action"
    local spec rate="${2:-6}"
    spec="$(normalize_port_spec "${1:-}")"
    [[ "$rate" =~ ^[0-9]{1,4}$ ]] || die "Rate must be an integer (connections/minute)"
    echo "[ratelimit] ${spec} -> max ${rate} new conns/min via ${BACKEND}"
    fw_ratelimit_port "$spec" "$rate"
    record_rate "$spec" "$rate"
    log_action RATELIMIT "${spec} throttled to ${rate}/min"
    json_ok "{\"backend\":\"${BACKEND}\",\"action\":\"ratelimit\",\"port\":\"${spec}\",\"rate_per_min\":${rate},\"ok\":true}"
}

cmd_unratelimit() {
    require_root "$action"
    local spec rate
    spec="$(normalize_port_spec "${1:-}")"
    rate="$(lookup_rate "$spec")"
    echo "[unratelimit] removing throttle on ${spec}"
    fw_unratelimit_port "$spec" "$rate"
    record_unrate "$spec"
    log_action UNRATELIMIT "${spec} throttle removed"
    json_ok "{\"backend\":\"${BACKEND}\",\"action\":\"unratelimit\",\"port\":\"${spec}\",\"ok\":true}"
}

cmd_backup() {
    require_root "$action"
    ensure_dirs
    local file="${FM_BACKUP_DIR}/fw-$(date '+%Y%m%d-%H%M%S').backup"
    {
        echo "# firewall_manager backup v2"
        echo "# created: $(date '+%Y-%m-%d %H:%M:%S')"
        echo "# host: $(hostname 2>/dev/null || echo unknown)"
        echo "# backend: ${BACKEND}"
        echo "[allow]"
        [[ -f "$FM_ALLOW_FILE" ]] && awk -F'|' '$3 == "allow" { print $2 }' "$FM_ALLOW_FILE" | sort -u
        echo "[ban]"
        [[ -f "$FM_BAN_FILE" ]] && awk -F'|' '{ print $2 "|" $3 }' "$FM_BAN_FILE"
        echo "[rate]"
        [[ -f "$FM_RATE_FILE" ]] && awk -F'|' '{ print $2 "|" $3 }' "$FM_RATE_FILE"
        echo "[raw]"
        fw_list_text | sed 's/^/#! /'
    } > "$file"
    echo "[backup] snapshot written to ${file}"
    log_action BACKUP "$(basename "$file")"
    json_ok "{\"backend\":\"${BACKEND}\",\"action\":\"backup\",\"file\":\"$(json_escape "$file")\",\"ok\":true}"
}

cmd_restore() {
    require_root "$action"
    local file="${1:-}"
    [[ -f "$file" ]] || die "Backup file not found: ${file:-<none>}"
    if [[ "${2:-}" != "--force" && "${FM_RESTORE_CONFIRM:-0}" != "1" ]]; then
        die "restore overwrites live rules - re-run with '--force' to confirm"
    fi
    echo "[restore] re-applying snapshot from ${file}"
    local section="" port_spec ip rate line applied=0 reason
    while IFS= read -r line; do
        case "$line" in
            "[allow]")  section="allow" ;;
            "[ban]")    section="ban" ;;
            "[rate]")   section="rate" ;;
            "[raw]")    section="raw" ;;
            \#!*)       ;;
            ""|\#*)     ;;
            *)
                case "$section" in
                    allow) validate_ip_or_spec "$line" allow
                           fw_allow_port "$line"; applied=$((applied + 1)) ;;
                    ban)   IFS='|' read -r ip reason <<< "$line"
                           validate_ip "$ip"
                           fw_ban_ip "$ip" "${reason:-restored}"
                           record_ban "$ip" "${reason:-restored from backup}"
                           applied=$((applied + 1)) ;;
                    rate)  IFS='|' read -r port_spec rate <<< "$line"
                           fw_ratelimit_port "$port_spec" "$rate"
                           record_rate "$port_spec" "$rate"
                           applied=$((applied + 1)) ;;
                esac ;;
        esac
    done < "$file"
    log_action RESTORE "${applied} rules from $(basename "$file")"
    json_ok "{\"backend\":\"${BACKEND}\",\"action\":\"restore\",\"applied\":${applied},\"ok\":true}"
}

validate_ip_or_spec() {
    local spec="$1"
    [[ "$spec" =~ ^[0-9]{1,5}/(tcp|udp)$ ]] || die "Bad allow entry in backup: $spec"
}

cmd_logs() {
    local n="${1:-20}"
    ensure_dirs
    echo "== Audit trail (last ${n}) =="
    if [[ -f "$FM_LOG_FILE" ]]; then
        tail -n "$n" "$FM_LOG_FILE"
    else
        echo "(log file is empty)"
    fi
    json_ok "{\"backend\":\"${BACKEND}\",\"action\":\"logs\",\"file\":\"$(json_escape "$FM_LOG_FILE")\",\"ok\":true}"
}

cmd_watch() {
    require_root "$action"
    local secs="${1:-10}" block="no"
    [[ "${2:-}" == "--block" ]] && block="yes"
    command -v ss >/dev/null 2>&1 || die "'ss' (iproute2) is required for watch"
    echo "[watch] sampling connections for ${secs}s (scan threshold: ${FM_SCAN_THRESHOLD} ports/peer)"
    local report
    report=$(timeout "$((secs + 5))" bash -c '
        end=$(( SECONDS + '"$secs"' ))
        while (( SECONDS < end )); do
            ss -H -tn 2>/dev/null | awk "\$1 ~ /ESTAB/ {print \$4\"|\"\$5}"
            sleep 1
        done
    ' | awk -F'|' -v thr="$FM_SCAN_THRESHOLD" '
        $2 != "" {
            ip = $2; sub(/:[0-9]+$/, "", ip)
            if (ip == "") next
            key = ip SUBSEP $1
            if (!(key in seen)) { seen[key] = 1; cnt[ip]++ }
        }
        END {
            for (ip in cnt) {
                if (cnt[ip] >= thr) printf "SUSPICIOUS %s %d\n", ip, cnt[ip]
            }
        }' || true)
    local flagged=0
    if [[ -z "$report" ]]; then
        echo "  no suspicious peers detected"
    else
        while read -r _ ip n; do
            echo "  [!] ${ip} touched ${n} distinct ports - probable port scan"
            flagged=$((flagged + 1))
            if [[ "$block" == "yes" ]]; then
                fw_ban_ip "$ip" "auto-ban: port scan (${n} ports)"
                record_ban "$ip" "watch: port scan"
                echo "      -> banned"
            fi
        done <<< "$report"
    fi
    log_action WATCH "flagged=${flagged} block=${block}"
    json_ok "{\"backend\":\"${BACKEND}\",\"action\":\"watch\",\"flagged\":${flagged},\"blocked\":\"${block}\",\"ok\":true}"
}

firewall_active() {
    case "$BACKEND" in
        firewalld) firewall-cmd --state >/dev/null 2>&1 ;;
        ufw)       ufw status 2>/dev/null | grep -q "Status: active" ;;
        nftables)  nft list ruleset 2>/dev/null | grep -q . ;;
        iptables)  iptables -S 2>/dev/null | grep -q . ;;
    esac
}

listening_ports() {
    command -v ss >/dev/null 2>&1 || { echo ""; return 0; }
    ss -H -tln 2>/dev/null | awk '{print $4}' \
        | awk -F: '{print $NF}' | sort -un | tr '\n' ',' | sed 's/,$//'
}

default_deny() {
    case "$BACKEND" in
        firewalld) local z
                   z=$(firewall-cmd --get-default-zone 2>/dev/null) || return 1
                   [[ "$(firewall-cmd --permanent --zone="$z" --get-target 2>/dev/null)" != "ACCEPT" ]] ;;
        ufw)       ufw status verbose 2>/dev/null | grep -qi "deny (default)" ;;
        nftables)  true ;;
        iptables)  iptables -S 2>/dev/null | grep -q "\-P INPUT DROP" ;;
    esac
}

cmd_report() {
    require_root "$action"
    ensure_dirs
    local active="false" score=100 rating open banned_n rate_n ports_json
    if firewall_active; then active="true"; else score=$((score - 60)); fi
    ports_json=$(listening_ports \
        | awk -F',' '{ out=""; for (i=1; i<=NF; i++) out = out (i>1 ? "," : "") "\"" $i "\""; print out }')
    open=$(listening_ports | awk -F, '{print NF}'); open=${open:-0}
    banned_n=0; [[ -f "$FM_BAN_FILE" ]] && banned_n=$(grep -c . "$FM_BAN_FILE" 2>/dev/null) || true
    rate_n=0;   [[ -f "$FM_RATE_FILE" ]] && rate_n=$(grep -c . "$FM_RATE_FILE" 2>/dev/null) || true
    banned_n=${banned_n:-0}; rate_n=${rate_n:-0}
    (( banned_n > 0 )) && score=$((score + 5)) || true
    (( rate_n   > 0 )) && score=$((score + 5)) || true
    if listening_ports | grep -qE '(^|,)22(,|$)' && (( rate_n == 0 )); then
        score=$((score - 15))
    fi
    if default_deny; then score=$((score + 20)); fi
    if [[ ! -w "$FM_LOG_FILE" && ! -w "$(dirname "$FM_LOG_FILE")" ]]; then
        score=$((score - 10))
    fi
    (( score > 100 )) && score=100 || true
    (( score < 0 )) && score=0 || true
    if   (( score >= 85 )); then rating="HARDENED"
    elif (( score >= 60 )); then rating="MODERATE"
    elif (( score >= 40 )); then rating="AT RISK"
    else rating="CRITICAL"; fi
    echo "== Security report (${BACKEND}) =="
    echo "  active: ${active}   listening ports: ${open}   bans: ${banned_n}   rate-limits: ${rate_n}"
    echo "  hardening score: ${score}/100 (${rating})"
    log_action REPORT "score=${score} rating=${rating}"
    json_ok "{\"backend\":\"${BACKEND}\",\"action\":\"report\",\"active\":${active},\"listening\":[${ports_json}],\"banned_count\":${banned_n},\"ratelimit_count\":${rate_n},\"score\":${score},\"rating\":\"${rating}\",\"ok\":true}"
}

usage() {
    cat <<EOF
${TOOL_NAME} v${TOOL_VERSION} - multi-backend firewall manager
Usage: $(basename "$0") <action> [args]
    status | list | allow PORT[/PROTO] | deny PORT[/PROTO]
    ban IP [REASON] | unban IP | banlist
    ratelimit PORT[/PROTO] [RATE] | unratelimit PORT[/PROTO]
    backup | restore FILE [--force] | report
    watch [SECONDS] [--block] | logs [N] | help
Backends: firewalld | ufw | nftables | iptables   (active: ${BACKEND})
EOF
}

main() {
    action="${1:-status}"
    [[ $# -gt 0 ]] && shift || true
    detect_backend
    ensure_dirs
    case "$action" in
        status)      cmd_status "$@" ;;
        list)        cmd_list "$@" ;;
        allow)       cmd_allow "$@" ;;
        deny)        cmd_deny "$@" ;;
        ban)         cmd_ban "$@" ;;
        unban)       cmd_unban "$@" ;;
        banlist)     cmd_banlist "$@" ;;
        ratelimit)   cmd_ratelimit "$@" ;;
        unratelimit) cmd_unratelimit "$@" ;;
        backup)      cmd_backup "$@" ;;
        restore)     cmd_restore "$@" ;;
        report)      cmd_report "$@" ;;
        watch)       cmd_watch "$@" ;;
        logs)        cmd_logs "$@" ;;
        help|-h|--help) usage ;;
        *)           usage >&2; die "Unknown action '${action}'" ;;
    esac
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
    main "$@"
fi