#!/usr/bin/env bash
set -euo pipefail

version="${1:?PostgreSQL version required}"
case "$version" in 16|17|18) ;; *) exit 2 ;; esac

docker exec --user root -e DEBIAN_FRONTEND=noninteractive rowquill-pg \
  sh -ec "apt-get update -qq && apt-get install -y -qq --no-install-recommends postgresql-$version-pldebugger"
docker exec rowquill-pg psql -v ON_ERROR_STOP=1 -U rowquill -d postgres \
  -c "ALTER SYSTEM SET shared_preload_libraries = 'plugin_debugger'"
docker restart rowquill-pg

for _ in {1..40}; do
  if docker exec rowquill-pg pg_isready -h 127.0.0.1 -U rowquill; then
    docker exec rowquill-pg psql -v ON_ERROR_STOP=1 -U rowquill -d postgres \
      -c 'CREATE DATABASE rowquill_debugger'
    docker exec rowquill-pg psql -v ON_ERROR_STOP=1 -U rowquill -d rowquill_debugger \
      -c 'CREATE SCHEMA rowquill_debug_api; CREATE EXTENSION pldbgapi WITH SCHEMA rowquill_debug_api; GRANT USAGE ON SCHEMA rowquill_debug_api TO PUBLIC'
    printf '%s\n' 'ROWQUILL_DEBUGGER_PG_URL=postgres://rowquill@127.0.0.1:55432/rowquill_debugger' >> "${GITHUB_ENV:?GITHUB_ENV required}"
    exit 0
  fi
  sleep 1
done
docker logs rowquill-pg
exit 1
