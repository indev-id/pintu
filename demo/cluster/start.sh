#!/bin/sh
# A small Kubernetes: a real k3s, but without a machine to run something on. Enough to look around and change things.
set -eu
rm -f /shared/cluster-token
k3s server --disable-agent --disable traefik,metrics-server,servicelb,local-storage,coredns --disable-helm-controller --tls-san cluster &

until kubectl get --raw /readyz >/dev/null 2>&1; do sleep 1; done
until kubectl get clusterrole admin >/dev/null 2>&1; do sleep 1; done
kubectl apply -f /demo/pintu.yaml -f /demo/shop.yaml
until [ -n "$(kubectl -n pintu get secret pintu-agent -o jsonpath='{.data.token}')" ]; do sleep 1; done
kubectl -n pintu get secret pintu-agent -o jsonpath='{.data.ca\.crt}' | base64 -d > /shared/cluster-ca.crt
kubectl -n pintu get secret pintu-agent -o jsonpath='{.data.token}' | base64 -d > /shared/cluster-token.new
mv /shared/cluster-token.new /shared/cluster-token   # now the healthcheck says yes
wait
