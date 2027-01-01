# Debug PL/pgSQL

[Documentation](../README.md) · [Connections](connections.md) · [Debugger tests](../development/testing.md#postgresql)

Use the debugger for a PostgreSQL function or procedure in a test database. It starts a new call to the selected routine.

> [!WARNING]
> RowQuill rolls back the debug transaction. Sequence increments and external actions can survive rollback. Check what the routine does before supplying arguments.

## Prepare PostgreSQL

1. Ask the server administrator to install [pldebugger](https://github.com/EnterpriseDB/pldebugger) for the server's PostgreSQL major version.
2. Add `plugin_debugger` to `shared_preload_libraries` alongside the existing entries. Schedule a server restart, then install the `pldbgapi` extension in the database being debugged. RowQuill supports extension versions 1.1 and 1.2.
3. Connect as the routine owner where possible. A superuser can also debug. The role needs `USAGE` on the routine and extension schemas and `EXECUTE` on the routine and required debugger API functions.

Check the active database with these two statements.

```sql
SHOW shared_preload_libraries;
SELECT extversion FROM pg_extension WHERE extname = 'pldbgapi';
```

Choose a `SECURITY INVOKER` routine with concrete argument types. Set-returning functions are unsupported. Procedures must be able to run inside a transaction block.

## Run a session

1. Select the routine in the explorer. Choose **Debug PL/pgSQL** or press `Ctrl+Alt+D` (`Cmd+Shift+D` on macOS).
2. Check the generated `SELECT` or `CALL` and enter the arguments for the declared PostgreSQL types.
3. Use arrow keys, `Home` or `End` to move through the source. Press `F9` on an executable line to toggle a breakpoint.
4. Press `F5` to start. The session pauses at the first statement. Inspect the current frame's variables while paused. Press `F10` to step over or `F5` to continue to the next breakpoint.
5. Press `Shift+F5` to stop and `Esc` to close the debugger. A session waiting at a breakpoint stops after five minutes of inactivity. The whole call, pauses included, can run for up to one hour.

## Check cleanup

The debugger uses two dedicated connections to the same server, database and role. It binds arguments and calls `pldbg_oid_debug` to set a local breakpoint for the target session.

If the connection breaks and RowQuill cannot confirm cleanup, ask an administrator to check **Tools → Sessions and locks** for application names beginning with `RowQuill debug target`. Verify the session before starting another call.
