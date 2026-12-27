#!/bin/sh
# MinIO with some pictures, and a user for the agent that can only open this bucket. The same commands as in docs/agent.md.
set -eu
minio server /data --quiet &

until mc alias set files http://127.0.0.1:9000 root demo-root >/dev/null 2>&1; do sleep 0.5; done
mc mb --ignore-existing files/photos
mc cp --quiet /demo/shop-window.png files/photos/2026/shop-window.png
echo "The grinder, from the front and from above. Taken by Eko." | mc pipe --quiet files/photos/2026/grinder/about.txt
echo "Everyone in the kitchen, December party. Ask before you print them." | mc pipe --quiet files/photos/team/about.txt

cat > /tmp/agent-photos.json <<'END'
{
  "Version": "2012-10-17",
  "Statement": [{
    "Effect": "Allow",
    "Action": ["s3:GetBucketLocation", "s3:ListBucket", "s3:ListBucketMultipartUploads", "s3:GetObject", "s3:PutObject",
      "s3:DeleteObject", "s3:AbortMultipartUpload", "s3:ListMultipartUploadParts"],
    "Resource": ["arn:aws:s3:::photos", "arn:aws:s3:::photos/*"]
  }]
}
END
mc admin policy create files agent-photos /tmp/agent-photos.json
mc admin user add files agent-photos demo-pintu
mc admin policy attach files agent-photos --user agent-photos || true   # it is still there after a restart
mc alias set pintu http://127.0.0.1:9000 agent-photos demo-pintu        # now the healthcheck says yes
wait
