#!/usr/bin/env python3
"""Capture and restore offline EMX recovery points with PostgreSQL and N1."""
import argparse
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import re
import selectors
import signal
import stat
import subprocess
import sys
import time
import uuid

from origin_setup import PRODUCT, SetupError, fingerprint, private_json, require

FORMAT = "emx-offline-recovery-v1"
MANIFEST = "recovery.json"
DUMP = "workspace.dump"
N1_RESTORE_FENCE = ".n1-restore-pending"
HEX = re.compile(r"[0-9a-f]{64}")
POINT = re.compile(r"[0-7][0-9A-HJKMNP-TV-Z]{25}")
SQL_NAME = re.compile(r"[a-z_][a-z0-9_]{0,62}")
INVENTORY = """
SELECT jsonb_build_object(
  'product', (SELECT product FROM mx_origin.identity WHERE singleton),
  'migrations', (SELECT jsonb_object_agg(version,sha256) FROM mx_origin.migrations),
  'pg_trgm', (SELECT extversion FROM pg_catalog.pg_extension WHERE extname='pg_trgm'),
  'nodes', coalesce((SELECT jsonb_agg(jsonb_build_object(
     'uid',n.uid,'fragment',n.fragment,'pools',coalesce((SELECT jsonb_agg(
          jsonb_build_array(p.pool_id,p.generation,p.data_shards,p.parity_shards,p.block_bytes)
          ORDER BY p.pool_id,p.generation)
          FROM mx_origin.storage_pools p WHERE p.node_uid=n.uid),'[]'::jsonb))
     ORDER BY n.uid) FROM mx_origin.storage_nodes n),'[]'::jsonb),
  'ready_objects', (SELECT count(*) FROM mx_origin.objects WHERE state='ready'),
  'retained_references', (SELECT count(*) FROM mx_origin.object_references));
"""
LOCK_WORKSPACE = r"""
SELECT format('LOCK TABLE %I.%I IN SHARE MODE NOWAIT;', schemaname, tablename)
FROM pg_catalog.pg_tables WHERE schemaname IN ('mx_origin','mx_workspace')
ORDER BY schemaname,tablename
\gexec
"""
NO_CLIENTS = """
SELECT CASE WHEN EXISTS (
    SELECT FROM pg_catalog.pg_stat_activity WHERE datname=current_database()
    AND backend_type IS DISTINCT FROM 'autovacuum worker' AND pid<>pg_backend_pid()
) THEN 'busy' ELSE 'idle' END;
"""
EMPTY_DATABASE = """
SELECT CASE WHEN EXISTS (
    SELECT FROM pg_catalog.pg_namespace WHERE nspname NOT IN
        ('public','pg_catalog','information_schema') AND left(nspname,3)<>'pg_'
    UNION ALL SELECT FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n
        ON n.oid=c.relnamespace WHERE n.nspname='public'
    UNION ALL SELECT FROM pg_catalog.pg_proc p JOIN pg_catalog.pg_namespace n
        ON n.oid=p.pronamespace WHERE n.nspname='public'
    UNION ALL SELECT FROM pg_catalog.pg_type t JOIN pg_catalog.pg_namespace n
        ON n.oid=t.typnamespace WHERE n.nspname='public'
    UNION ALL SELECT FROM pg_catalog.pg_extension WHERE extname<>'plpgsql'
) THEN 'occupied' ELSE 'empty' END;
"""


def canonical(value):
    path = Path(value)
    require(path.is_absolute() and path == path.resolve(), "Use canonical absolute recovery paths")
    return path


def private_file(value, *, size=None):
    path = canonical(value)
    info = path.lstat()
    require(stat.S_ISREG(info.st_mode) and info.st_uid == os.geteuid() and info.st_mode & 0o077 == 0,
            "Recovery data and credentials must be owner-only regular files")
    require(size is None or info.st_size <= size, "Recovery settings exceed their size limit")
    return path


def load_json(value):
    with private_file(value, size=1024 * 1024).open("rb") as handle:
        value = json.load(handle)
    require(isinstance(value, dict), "Recovery settings must be a JSON object")
    return value


def sync_directory(path):
    fd = os.open(path, os.O_RDONLY | os.O_DIRECTORY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def run(command, label, env, timeout):
    try:
        result = subprocess.run(command, env=env, text=True, stdout=subprocess.PIPE,
                                stderr=subprocess.PIPE, check=False, timeout=timeout)
    except (OSError, subprocess.TimeoutExpired):
        raise SetupError(f"{label} could not finish") from None
    require(result.returncode == 0, f"{label} failed (exit {result.returncode})")
    return result.stdout


class Postgres:
    def __init__(self, tools, settings):
        self.tools = canonical(tools)
        socket_dir = canonical(settings["socket"])
        require(socket_dir.is_dir(), "Use a local PostgreSQL socket directory")
        port = settings["port"]
        require(type(port) is int and 1 <= port <= 65535, "Invalid PostgreSQL port")
        require((socket_dir / f".s.PGSQL.{port}").is_socket(), "Selected PostgreSQL socket is unavailable")
        for name in ("user", "database"):
            require(SQL_NAME.fullmatch(settings[name]) is not None, "Invalid explicit PostgreSQL name")
        require(settings["database"] not in {"postgres", "template0", "template1"},
                "Select a dedicated EMX database")
        self.env = {name: value for name, value in os.environ.items()
                    if not name.startswith("PG")}
        self.env.update(PGHOST=str(socket_dir), PGPORT=str(port), PGUSER=settings["user"],
                        PGDATABASE=settings["database"], PGCONNECT_TIMEOUT="5",
                        PGPASSFILE="/dev/null", PGSERVICEFILE="/dev/null",
                        PGCLIENTENCODING="UTF8", LC_ALL="C")
        self.client = None
        self.buffer = b""

    @contextmanager
    def exclusive_operation(self):
        with subprocess.Popen([self.tools / "psql", "-XqwAt", "--set=ON_ERROR_STOP=1"],
                              env=self.env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              stderr=subprocess.DEVNULL) as client:
            self.client = client
            try:
                acquired = self.sql("""BEGIN;
                    SET LOCAL idle_in_transaction_session_timeout=0;
                    SELECT pg_try_advisory_xact_lock(34780942827110);""")
                require(acquired == "t", "Another recovery operation owns this database")
                self.quiet()
                yield
            finally:
                try:
                    client.stdin.close()
                except BrokenPipeError:
                    pass
                try:
                    client.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    client.kill()
                    client.wait()
                self.client = None

    def sql(self, statement):
        marker = uuid.uuid4().hex.encode()
        try:
            self.client.stdin.write(statement.encode() + b"\n\\echo " + marker + b"\n")
            self.client.stdin.flush()
        except BrokenPipeError:
            raise self.client_failure() from None
        deadline = time.monotonic() + 30
        with selectors.DefaultSelector() as ready:
            ready.register(self.client.stdout, selectors.EVENT_READ)
            output = []
            while True:
                line, separator, remaining = self.buffer.partition(b"\n")
                if separator:
                    self.buffer = remaining
                    if line == marker:
                        return b"\n".join(output).decode()
                    output.append(line)
                    continue
                require(ready.select(max(deadline - time.monotonic(), 0)),
                        "PostgreSQL recovery check timed out")
                content = os.read(self.client.stdout.fileno(), 65536)
                if not content:
                    raise self.client_failure()
                self.buffer += content

    def client_failure(self):
        try:
            code = self.client.wait(timeout=1)
        except subprocess.TimeoutExpired:
            code = None
        if code == 127:
            return SetupError("The PostgreSQL client could not start. Check the configured binaries and the worker's library environment.")
        if code == 2:
            return SetupError("The PostgreSQL recovery connection was refused or closed. Check the configured socket, database and backup role.")
        return SetupError("PostgreSQL recovery check failed; inspect locks, privileges and schema")

    def quiet(self):
        self.sql("SELECT pg_stat_clear_snapshot();")
        require(self.sql(NO_CLIENTS) == "idle",
                "Stop all EMX clients and workers for this database before offline recovery")

    def inventory(self):
        inventory = json.loads(self.sql(INVENTORY))
        require(inventory["product"] == PRODUCT and bool(inventory["migrations"]) and bool(inventory["pg_trgm"]),
                "PostgreSQL does not contain the EMX schema")
        return inventory

    def dump(self, path, timeout):
        run([self.tools / "pg_dump", "-w", "--format=custom", "--no-owner", "--no-acl",
             "--schema=mx_origin", "--schema=mx_workspace", "--extension=pg_trgm", "--file", path],
            "PostgreSQL dump", self.env, timeout)
        with private_file(path).open("rb") as handle:
            os.fsync(handle.fileno())

    def restore_receipt(self):
        if self.sql("SELECT to_regclass('emx_recovery.receipt') IS NOT NULL;") != "t":
            return None
        return self.sql("SELECT authority FROM emx_recovery.receipt WHERE singleton;")

    def restore(self, path, authority, timeout):
        require(HEX.fullmatch(authority), "Invalid recovery authority")
        receipt = f"""
CREATE SCHEMA emx_recovery;
REVOKE ALL ON SCHEMA emx_recovery FROM PUBLIC;
CREATE TABLE emx_recovery.receipt (singleton boolean PRIMARY KEY CHECK (singleton), authority text NOT NULL);
INSERT INTO emx_recovery.receipt VALUES (true, '{authority}');
"""
        # A truncated producer or a lost pipe never issues COMMIT. The
        # receipt and all archive statements become visible together.
        pipeline = r"""
        {
            printf 'BEGIN;\n'
            "$1" --no-owner --no-privileges --file=- "$3" || exit "$?"
            printf '\n%s\nCOMMIT;\n' "$4"
        } | "$2" -XqwAt --file=- --set=ON_ERROR_STOP=1
        """
        with subprocess.Popen(["/bin/sh", "-c", pipeline, "emx-restore",
                               self.tools / "pg_restore", self.tools / "psql",
                               path, receipt], env=self.env, start_new_session=True,
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) as process:
            try:
                status = process.wait(timeout=timeout)
            except subprocess.TimeoutExpired:
                try:
                    os.killpg(process.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                process.wait()
                raise SetupError("PostgreSQL restore exceeded the configured timeout") from None
        require(status == 0 and self.restore_receipt() == authority,
                "PostgreSQL restore did not commit the verified archive")


def by_uid(items):
    indexed = {}
    for item in items:
        uid = item["uid"]
        require(uid == str(uuid.UUID(uid)) and uid not in indexed, "Invalid or duplicate storage owner UUID")
        indexed[uid] = item
    return indexed


def require_matching_nodes(inventory, configured):
    require(set(by_uid(inventory["nodes"])) == set(configured),
            "Recovery configuration must cover exactly the enrolled N1 owners")


def matching_config(owner, node):
    path = private_file(node["config"], size=1024 * 1024)
    config = load_json(path)
    # Use N1's effective JSON snapshot. N1 validates it and opens the
    # enrolled roots under exclusive leases during its own capture.
    require(owner["fragment"] in {fragment["alias"] for fragment in config["fragments"]},
            "The N1 configuration does not contain the registered EMX fragment")
    fields = ("id", "generation", "data_shards", "parity_shards", "block_bytes")
    actual = sorted(tuple(pool["layout"][field] for field in fields) for pool in config["pools"])
    expected = {tuple(pool) for pool in owner["pools"]}
    require(expected and expected.issubset(actual), "The N1 configuration does not match the enrolled pools")
    return path


def n1_action(tool, action, node, args, timeout):
    output = run([tool, action, "--repository", canonical(node["repository"]),
                  "--key", private_file(node["key"]), *args],
                 f"N1 {action} for owner {node['uid']}", os.environ.copy(), timeout)
    return json.loads(output)


def verify_n1(tool, node, point, timeout):
    require(isinstance(point, str) and POINT.fullmatch(point) is not None, "Invalid N1 recovery point ID")
    verified = n1_action(tool, "verify", node, ["--snapshot", point], timeout)
    require(verified.get("verified") == point, "N1 returned a different recovery point")

def load_bundle(bundle):
    manifest = load_json(bundle / MANIFEST)
    require(manifest.get("format") == FORMAT and manifest.get("product") == PRODUCT,
            "Select a completed EMX recovery bundle")
    digest = manifest.get("database_sha256")
    require(isinstance(digest, str) and HEX.fullmatch(digest) is not None
            and fingerprint(private_file(bundle / DUMP)) == digest,
            "PostgreSQL archive checksum mismatch")
    return manifest


def verify_points(settings, manifest):
    configured = by_uid(settings["nodes"])
    require_matching_nodes(manifest["inventory"], configured)
    points = manifest["points"]
    require(set(points) == set(configured), "The recovery bundle lacks an N1 owner")
    tool = canonical(settings["n1_backup"])
    for uid, point in points.items():
        verify_n1(tool, configured[uid], point, settings["timeout_seconds"])
    return configured


def verify(settings, bundle):
    manifest = load_bundle(bundle)
    nodes = verify_points(settings, manifest)
    return {"verified": True, "n1_owners": len(nodes)}


def capture(settings, bundle):
    timeout = settings["timeout_seconds"]
    pg = Postgres(settings["pg_bin"], settings["postgres"])
    tool = canonical(settings["n1_backup"])
    configured = by_uid(settings["nodes"])
    require(not bundle.exists(), "Use a new recovery bundle directory")
    with pg.exclusive_operation():
        pg.sql(LOCK_WORKSPACE)
        inventory = pg.inventory()
        require_matching_nodes(inventory, configured)
        sources = [matching_config(owner, configured[owner["uid"]]) for owner in inventory["nodes"]]
        bundle.mkdir(mode=0o700)
        pg.dump(bundle / DUMP, timeout)
        digest = fingerprint(bundle / DUMP)
        points = {}
        for owner, source in zip(inventory["nodes"], sources, strict=True):
            uid = owner["uid"]
            node = configured[uid]
            point = n1_action(tool, "capture", node, ["--config", source], timeout)
            require(point.get("capture_mode") == "offline_all" and point.get("service_control") is True,
                    "N1 did not capture offline service identity")
            verify_n1(tool, node, point["id"], timeout)
            points[uid] = point["id"]
            print(f"Captured N1 owner {uid}", file=sys.stderr)
        pg.quiet()
        private_json(bundle / MANIFEST, {
            "format": FORMAT, "product": PRODUCT, "database_sha256": digest,
            "inventory": inventory, "points": points,
        })
        sync_directory(bundle.parent)
    return {"captured": True, "n1_owners": len(points), "ready_objects": inventory["ready_objects"]}


def restore_targets(configured, bundle, started=()):
    paths = set()
    outputs = set()
    bindings = {}
    for uid, node in configured.items():
        require(isinstance(node["members"], list) and node["members"], "Supply the ordered N1 recovery members")
        config = canonical(node["output_config"])
        require(config.parent.is_dir() and (uid in started or not config.exists()) and config not in outputs,
                "Use distinct, new N1 recovery configurations")
        outputs.add(config)
        repo = canonical(node["repository"])
        member_identities = []
        for member in node["members"]:
            target = canonical(member)
            require(target.is_dir() and (uid in started or not any(target.iterdir())) and target not in paths,
                    "Use distinct, empty N1 recovery members")
            require(not target.is_relative_to(repo) and not repo.is_relative_to(target),
                    "N1 recovery members and repository must be separate")
            identity = target.stat()
            member_identities.append([identity.st_dev, identity.st_ino])
            paths.add(target)
        parent = config.parent.stat()
        bindings[uid] = {"members": member_identities, "config_directory": [parent.st_dev, parent.st_ino]}
    require(all(not bundle.is_relative_to(path) and not path.is_relative_to(bundle)
                and all(not config.is_relative_to(path) for config in outputs)
                and not any(path != other and path.is_relative_to(other) for other in paths)
                for path in paths), "Recovery members, configs and bundle must be separate")
    return bindings


def plan_digest(value):
    return hashlib.sha256(json.dumps(value, sort_keys=True, separators=(",", ":")).encode()).hexdigest()


def restored_owner(owner, node):
    config = matching_config(owner, {"config": node["output_config"]})
    roots = [root for pool in load_json(config)["pools"] for root in pool["roots"]]
    require(roots == node["members"], "Restored N1 configuration selects different members")


def restore(settings, bundle):
    manifest = load_bundle(bundle)
    inventory = manifest["inventory"]
    points = manifest["points"]
    configured = by_uid(settings["nodes"])
    require_matching_nodes(inventory, configured)
    owners = by_uid(inventory["nodes"])
    require(set(points) == set(configured), "The recovery bundle lacks an N1 owner")
    pg = Postgres(settings["pg_bin"], settings["postgres"])
    tool = canonical(settings["n1_backup"])
    timeout = settings["timeout_seconds"]
    journal = bundle / f"restore-{plan_digest({'postgres': settings['postgres'], 'nodes': configured})}.json"
    with pg.exclusive_operation():
        verify_points(settings, manifest)
        state = load_json(journal) if os.path.lexists(journal) else None
        started = state["started"] if state else []
        require(isinstance(started, list) and set(started).issubset(configured),
                "Invalid recovery journal owner list")
        bindings = restore_targets(configured, bundle, started)
        authority = plan_digest({"manifest": manifest, "postgres": settings["postgres"],
                                 "nodes": configured, "bindings": bindings})
        if state:
            require(state["authority"] == authority,
                    "Recovery target identity changed since the first restore attempt")
        receipt = pg.restore_receipt()
        if receipt is not None:
            require(state and receipt == authority and set(started) == set(configured),
                    "This database belongs to a different recovery operation")
        else:
            require(pg.sql(EMPTY_DATABASE) == "empty",
                    "Restore requires an empty target database; existing data is not replaced")
        if not state:
            state = {"authority": authority, "started": started}
            private_json(journal, state)
        for uid, point in points.items():
            node = configured[uid]
            output = canonical(node["output_config"])
            if uid in started and output.exists():
                restored_owner(owners[uid], node)
                continue
            require(receipt is None, "A committed recovery is missing its N1 service configuration")
            args = ["--snapshot", point, "--output-config", canonical(node["output_config"])]
            for member in node["members"]:
                args += ["--target", canonical(member)]
            if uid not in started:
                started.append(uid)
                private_json(journal, state)
            elif any((Path(member) / N1_RESTORE_FENCE).exists() for member in node["members"]):
                args.append("--resume")
            report = n1_action(tool, "restore", node, args, timeout)
            require(report.get("restored") == point, "N1 restored a different recovery point")
            restored_owner(owners[uid], node)
            print(f"Restored N1 owner {uid}", file=sys.stderr)
        pg.quiet()
        if receipt is None:
            pg.restore(bundle / DUMP, authority, timeout)
        require(pg.inventory() == inventory, "Restored PostgreSQL inventory differs from the captured catalogue")
    return {"restored": True, "n1_owners": len(configured), "native_readback_required": True}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=["capture", "verify", "restore"])
    parser.add_argument("--settings", required=True)
    parser.add_argument("--bundle", required=True)
    args = parser.parse_args()
    settings = load_json(args.settings)
    timeout = settings["timeout_seconds"]
    require(type(timeout) is int and 1 <= timeout <= 86400, "Choose a recovery operation timeout from 1 to 86400 seconds")
    bundle = canonical(args.bundle)
    if args.command != "capture":
        info = bundle.stat()
        require(bundle.is_dir() and info.st_uid == os.geteuid() and info.st_mode & 0o077 == 0,
                "Use an owner-only recovery bundle directory")
    report = {"capture": capture, "verify": verify, "restore": restore}[args.command](settings, bundle)
    print(json.dumps(report))


if __name__ == "__main__":
    os.umask(0o077)
    try:
        main()
    except (SetupError, OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
        print("EMX recovery: " + (str(error) if isinstance(error, SetupError) else
                                 "invalid or inaccessible recovery data; inspect locally"), file=sys.stderr)
        sys.exit(1)
