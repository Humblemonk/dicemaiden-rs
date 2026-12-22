#!/bin/sh
# Submit (or preview, with --dry-run) the current server count to top.gg.
# Works only with multi-process sharding.
#
# Intended to be run by hand against a live deployment:
#   kubectl exec deploy/dicemaiden-rs -- topgg.sh --dry-run
set -eu

# shellcheck source=tools/dicemaiden-env.sh
# shellcheck disable=SC1091
. "$(dirname "$0")/dicemaiden-env.sh"
load_env /app/.env

# The number in your bot's top.gg URL: usually its Application ID from the Discord
# developer portal, but an older listing can have a different one.
: "${TOPGG_BOT_ID:?TOPGG_BOT_ID not set}"

# DATABASE_URL is a sqlx URL (sqlite:data/main.db, sqlite:/app/data/main.db,
# sqlite:///app/data/main.db). Relative paths resolve against /app, which is both
# the bot's WORKDIR and the volume mount point in production.
if [ -n "${DATABASE_URL:-}" ]; then
	db=${DATABASE_URL#sqlite:}
	db=${db#//}
	db=${db%%\?*}
	case "$db" in
	/*) ;;
	*) db=/app/$db ;;
	esac
else
	db=/app/main.db
fi

if [ ! -f "$db" ]; then
	echo "database not found at $db" >&2
	exit 1
fi

# -readonly avoids creating an empty database on a bad path and avoids taking a
# write lock while the bot is running; .timeout matches the old Ruby busy_timeout.
query() {
	sqlite3 -readonly -cmd '.timeout 10000' "$db" "$@"
}

query -column -header \
	'SELECT process_id, shard_start, shard_count, server_count, timestamp
     FROM process_stats ORDER BY shard_start;'

servers=$(query 'SELECT COALESCE(SUM(server_count), 0) FROM process_stats;')
shards=${TOTAL_SHARDS:-$(query 'SELECT COALESCE(MAX(total_shards), 0) FROM process_stats;')}

echo
echo "total: ${servers} servers across ${shards} shards"

if [ "$servers" -eq 0 ]; then
	echo "refusing to submit a count of zero: this script needs multi-process sharding (SHARD_COUNT, SHARD_START and TOTAL_SHARDS), and a bot that has already saved its first statistics" >&2
	exit 1
fi

if [ "${1:-}" = "--dry-run" ]; then
	echo "--dry-run: not submitting"
	exit 0
fi

# API is the legacy name for this token, kept so existing deployments keep working.
token=${TOPGG_TOKEN:-${API:-}}
if [ -z "$token" ]; then
	echo "neither TOPGG_TOKEN nor API is set" >&2
	exit 1
fi

# --proto pins https; no -L, so the Authorization header cannot follow a redirect.
response=$(curl -s -w '\n%{http_code}' -X POST \
	--proto '=https' --connect-timeout 10 --max-time 30 \
	-H "Authorization: ${token}" \
	-H 'Content-Type: application/json' \
	-d "{\"shard_count\": ${shards}, \"server_count\": ${servers}}" \
	"https://top.gg/api/bots/${TOPGG_BOT_ID}/stats")

# The status code is appended on its own trailing line by -w above.
code=$(printf '%s' "$response" | tail -n 1)
body=$(printf '%s' "$response" | sed '$d')

if [ "$code" = "200" ]; then
	echo "submitted"
else
	echo "top.gg rejected the update: HTTP ${code}" >&2
	if [ -n "$body" ]; then
		printf '%s\n' "$body" >&2
	fi
	exit 1
fi
