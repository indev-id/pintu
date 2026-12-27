#!/bin/sh
# A small Linux server, and the agents of the demo.
set -eu
export PINTU_AGENT_CONFIG=/data/web-1/agent.toml PINTU_AGENT_STATE=/data/web-1/state

for user in deploy ops; do
  id $user >/dev/null 2>&1 || adduser -D -s /bin/sh $user
  sed -i "s/^$user:!:/$user:*:/" /etc/shadow   # no password, but not locked
done
echo "This is web-1, a demo server." > /etc/motd
ssh-keygen -A >/dev/null

mkdir -p /var/log/shop /srv/shop/releases
cp -n /demo/shop/* /srv/shop/
for v in 2.2 2.3; do [ -f /srv/shop/releases/shop-$v.tar ] || head -c 300000 /dev/urandom > /srv/shop/releases/shop-$v.tar; done
chown -R deploy /srv/shop && chown -R ops /srv/shop/releases
(
  n=4711
  while :; do
    n=$((n + 1))
    echo "$(date -u +%FT%TZ) info  order $n paid" >> /var/log/shop/app.log
    [ $((n % 5)) -ne 0 ] || echo "$(date -u +%FT%TZ) warn  checkout took $((n % 7 + 2)) seconds" >> /var/log/shop/app.log
    sleep 4
  done
) &

# Stands in for the providers of the four buckets. At the same address for the agent and for you.
python3 /demo/cloud.py 3928 0.0.0.0 &

[ -f "$PINTU_AGENT_CONFIG" ] || python3 /demo/agents.py first
[ -f /shared/people.json ] || python3 /demo/agents.py later &
pintu agent trust-ssh
/usr/sbin/sshd
exec pintu agent run
