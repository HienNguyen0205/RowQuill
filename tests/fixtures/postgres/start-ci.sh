#!/usr/bin/env bash
set -euo pipefail

version="${1:?PostgreSQL version required}"
fixture="$(mktemp -d)"
openssl req -x509 -newkey rsa:2048 -nodes -keyout "$fixture/ca.key" -out "$fixture/ca.pem" -days 2 -subj '/CN=RowQuill CI CA'
openssl req -newkey rsa:2048 -nodes -keyout "$fixture/server.key" -out "$fixture/server.csr" -subj '/CN=localhost'
printf '%s\n' 'subjectAltName=DNS:localhost' > "$fixture/server.ext"
openssl x509 -req -in "$fixture/server.csr" -CA "$fixture/ca.pem" -CAkey "$fixture/ca.key" -CAcreateserial -out "$fixture/server.crt" -days 2 -extfile "$fixture/server.ext"

docker run --detach --name rowquill-pg --publish 127.0.0.1:55432:5432 \
  -e POSTGRES_USER=rowquill -e POSTGRES_HOST_AUTH_METHOD=trust "postgres:${version}-bookworm"
wait_for_postgres() {
  for _ in {1..40}; do
    if docker exec rowquill-pg pg_isready -h 127.0.0.1 -U rowquill; then return; fi
    sleep 1
  done
  docker logs rowquill-pg
  return 1
}
wait_for_postgres
docker cp "$fixture/server.key" rowquill-pg:/tmp/server.key
docker cp "$fixture/server.crt" rowquill-pg:/tmp/server.crt
docker exec -u root rowquill-pg sh -c 'chown postgres:postgres /tmp/server.key /tmp/server.crt && chmod 600 /tmp/server.key'
docker exec rowquill-pg psql -v ON_ERROR_STOP=1 -U rowquill -d postgres \
  -c "ALTER SYSTEM SET ssl = on" -c "ALTER SYSTEM SET ssl_cert_file = '/tmp/server.crt'" \
  -c "ALTER SYSTEM SET ssl_key_file = '/tmp/server.key'"
docker restart rowquill-pg
wait_for_postgres

{
  printf '%s\n' 'ROWQUILL_TEST_PG_URL=postgres://rowquill@127.0.0.1:55432/postgres'
  printf '%s\n' 'ROWQUILL_TEST_PG_TLS_URL=postgres://rowquill@localhost:55432/postgres'
  printf 'ROWQUILL_TEST_PG_CA=%s\n' "$fixture/ca.pem"
  printf '%s\n' 'ROWQUILL_REQUIRE_TLS_FIXTURE=1'
} >> "${GITHUB_ENV:?GITHUB_ENV required}"
