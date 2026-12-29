#!/bin/sh
# Starts the given release binary on a temp data folder and a free port, and checks that it serves
# the embedded page.
set -eu

data=$(mktemp -d)
AGENTS_FARM_DATA_DIR=$data AGENTS_FARM_PORT=0 "$1" >"$data/stdout" &
pid=$!
trap 'kill "$pid" 2>/dev/null || true' EXIT

address=
tries=0
while [ -z "$address" ]; do
	if [ "$tries" -eq 30 ]; then
		echo "$1 printed no address in 30 seconds" >&2
		exit 1
	fi
	tries=$((tries + 1))
	sleep 1
	address=$(sed -n 's/^listening on //p' "$data/stdout")
done

if ! curl -sS --fail --max-time 10 "$address/" | grep '<div id="root">'; then
	echo "$address did not serve the embedded page" >&2
	exit 1
fi
echo "$address served the embedded page"
