#!/usr/bin/env bash
set -euo pipefail

fixture="$(mktemp -d)"
mkdir "$fixture/certs"
openssl req -x509 -newkey rsa:2048 -nodes -keyout "$fixture/ca.key" -out "$fixture/certs/ca.pem" -days 2 -subj '/CN=RowQuill MySQL CI CA'
openssl req -newkey rsa:2048 -nodes -keyout "$fixture/certs/server.key" -out "$fixture/server.csr" -subj '/CN=localhost'
printf '%s\n' 'subjectAltName=DNS:localhost' > "$fixture/server.ext"
openssl x509 -req -in "$fixture/server.csr" -CA "$fixture/certs/ca.pem" -CAkey "$fixture/ca.key" -CAcreateserial -out "$fixture/certs/server.pem" -days 2 -extfile "$fixture/server.ext"
chmod 755 "$fixture/certs"
chmod 644 "$fixture/certs/server.key"

docker run --detach --rm --name rowquill-mysql --publish 127.0.0.1::3306 \
  --mount "type=bind,source=$fixture/certs,target=/rowquill-tls,readonly" \
  -e MYSQL_ROOT_PASSWORD=rowquill-ci-root -e MYSQL_DATABASE=rowquill -e MYSQL_USER=rowquill \
  -e MYSQL_PASSWORD=rowquill-m2-fixture mysql:8.4 \
  --ssl-ca=/rowquill-tls/ca.pem --ssl-cert=/rowquill-tls/server.pem --ssl-key=/rowquill-tls/server.key \
  --require-secure-transport=ON --local-infile=OFF
published="$(docker port rowquill-mysql 3306/tcp)"
mysql_port="${published##*:}"

for _ in {1..60}; do
  if docker exec -e MYSQL_PWD=rowquill-m2-fixture rowquill-mysql mysql --protocol=TCP --host=127.0.0.1 --user=rowquill --ssl-mode=REQUIRED --database=rowquill -e 'SELECT 1' >/dev/null 2>&1; then
    {
      printf 'ROWQUILL_TEST_MYSQL_PORT=%s\n' "$mysql_port"
      printf '%s\n' 'ROWQUILL_TEST_MYSQL_PASSWORD=rowquill-m2-fixture'
      printf 'ROWQUILL_TEST_MYSQL_CA=%s\n' "$fixture/certs/ca.pem"
    } >> "${GITHUB_ENV:?GITHUB_ENV required}"
    exit 0
  fi
  sleep 1
done
docker logs rowquill-mysql
exit 1
