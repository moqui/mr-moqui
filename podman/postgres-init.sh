#!/bin/sh
# Makes the server's role and database in the Postgres of the compose stacks (podman/README.md), as docs/Run-Deploy.md
# "The database's role" has them: a role that owns its database and is no superuser. The postgres image runs the files
# of /docker-entrypoint-initdb.d once, as its superuser, when the data volume is empty, and never again.
#
# From the environment: MOQUI_DB_NAME, MOQUI_DB_USER and MOQUI_DB_PASSWORD (the server's), POSTGRES_USER (the image's
# superuser, postgres unless set).
set -eu
: "${MOQUI_DB_NAME:?}" "${MOQUI_DB_USER:?}" "${MOQUI_DB_PASSWORD:?}"
admin="${POSTGRES_USER:-postgres}"
if [ "$MOQUI_DB_USER" = "$admin" ]; then
    echo "MOQUI_DB_USER is $admin, the superuser of this Postgres: name another role for the server" >&2
    exit 1
fi

psql -v ON_ERROR_STOP=1 --no-psqlrc --no-password --quiet --username "$admin" --dbname postgres <<'SQL'
-- a statement that fails is not logged with the password in it
SET log_min_error_statement = panic;
\getenv owner MOQUI_DB_USER
\getenv password MOQUI_DB_PASSWORD
\getenv database MOQUI_DB_NAME
CREATE ROLE :"owner" LOGIN PASSWORD :'password' NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS;
-- every session and setting, for the Tools app's activity and settings screens; no file and no program
GRANT pg_monitor TO :"owner";
-- a read-only run of the SQL runner takes this role, which reads what the server's role makes
CREATE ROLE moqui_sql_reader NOLOGIN;
GRANT pg_monitor TO moqui_sql_reader;
GRANT moqui_sql_reader TO :"owner" WITH INHERIT FALSE, SET TRUE;
CREATE DATABASE :"database" OWNER :"owner";

\connect :"database"
ALTER DEFAULT PRIVILEGES FOR ROLE :"owner" GRANT SELECT ON TABLES TO moqui_sql_reader;
ALTER DEFAULT PRIVILEGES FOR ROLE :"owner" GRANT SELECT ON SEQUENCES TO moqui_sql_reader;
ALTER DEFAULT PRIVILEGES FOR ROLE :"owner" GRANT USAGE ON SCHEMAS TO moqui_sql_reader;
-- the extensions only a superuser makes, where the image has them (the plain postgres image has no pgvector);
-- pg_stat_statements counts once the server has it in shared_preload_libraries
SELECT format('CREATE EXTENSION IF NOT EXISTS %I', name) FROM pg_available_extensions
 WHERE name IN ('vector', 'pg_stat_statements') ORDER BY name \gexec
SELECT format('GRANT EXECUTE ON FUNCTION pg_stat_statements_reset TO %I', :'owner') FROM pg_extension
 WHERE extname = 'pg_stat_statements' \gexec
SQL
