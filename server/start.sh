#!/bin/sh
# A new disk belongs to root. Give the data folder to an ordinary user, then run as that user.
set -e
if [ "$(id -u)" = 0 ]; then
  mkdir -p "$KESTREL_DATA"
  [ "$(stat -c %u "$KESTREL_DATA")" = 10001 ] || chown -R 10001:10001 "$KESTREL_DATA"
  exec setpriv --reuid=10001 --regid=10001 --clear-groups --no-new-privs /usr/local/bin/kestrel "$@"
fi
exec /usr/local/bin/kestrel "$@"
