#!/bin/sh
# Silo with some pictures, and a user for the agent that can only open this bucket. The same commands as in docs/agent.md.
# The buckets archive and analytics are here too. They stand for ones at Hetzner and Google, which people reach through the agent.
set -eu
silo server /data --quiet &

until mc alias set files http://127.0.0.1:9000 root demo-root >/dev/null 2>&1; do sleep 0.5; done
mc mb --ignore-existing files/photos files/archive files/analytics
echo "Contract with the roastery, signed in March." | mc pipe --quiet files/archive/2025/contracts/roastery.txt
echo "Lease of the shop, until 2031." | mc pipe --quiet files/archive/2025/contracts/lease.txt
printf "day,visitors,orders\n2026-12-01,412,37\n2026-12-02,388,31\n" | mc pipe --quiet files/analytics/december.csv
mc cp --quiet /demo/shop-window.png files/photos/2026/shop-window.png
echo "The grinder, from the front and from above. Taken by Eko." | mc pipe --quiet files/photos/2026/grinder/about.txt
echo "Everyone in the kitchen, December party. Ask before you print them." | mc pipe --quiet files/photos/team/about.txt

# A user that can only open these buckets
agent() {
  name=$1 all=""; shift
  for b in "$@"; do all="$all${all:+, }\"arn:aws:s3:::$b\", \"arn:aws:s3:::$b/*\""; done
  cat > "/tmp/$name.json" <<END
{
  "Version": "2012-10-17",
  "Statement": [{
    "Effect": "Allow",
    "Action": ["s3:GetBucketLocation", "s3:ListBucket", "s3:ListBucketMultipartUploads", "s3:GetObject", "s3:PutObject",
      "s3:DeleteObject", "s3:AbortMultipartUpload", "s3:ListMultipartUploadParts"],
    "Resource": [$all]
  }]
}
END
  mc admin policy create files "$name" "/tmp/$name.json"
  mc admin user add files "$name" demo-pintu
  mc admin policy attach files "$name" --user "$name" || true   # it is still there after a restart
}
agent agent-files archive analytics
agent agent-photos photos
mc alias set pintu http://127.0.0.1:9000 agent-photos demo-pintu        # now the healthcheck says yes
wait
