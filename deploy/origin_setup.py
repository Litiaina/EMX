#!/usr/bin/env python3
"""Origin-only, offline first-deployment preparation. No host service activation.

The complete application port is held. This deliberately cannot install/start a
production Origin service yet. It prepares all three components in an explicitly
selected empty directory, exercising the real PostgreSQL and N1 tools. Never
uses a host/default PostgreSQL cluster, production fragment or automatic apt.
An optional dedicated member directory can be on a separate filesystem.
"""
import argparse
import fcntl
import getpass
import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import socket
import stat
import subprocess
import sys
import tempfile
import time
from urllib.parse import quote
import uuid

PRODUCT = "litiaina-mx-origin"
FORMAT = "origin-deployment-preparation-v1"


class SetupError(Exception):
    pass


def require(condition, message):
    if not condition:
        raise SetupError(message)


def private_json(path, value):
    """Atomic replace + file/parent durability. The installation root is private."""
    fd, temporary = tempfile.mkstemp(prefix=".setup-", dir=path.parent)
    try:
        with os.fdopen(fd, "w") as output:
            json.dump(value, output, indent=2)
            output.write("\n")
            output.flush()
            os.fsync(output.fileno())
        os.replace(temporary, path)
        directory = os.open(path.parent, os.O_RDONLY | os.O_DIRECTORY)
        try:
            os.fsync(directory)
        finally:
            os.close(directory)
    finally:
        if os.path.exists(temporary):
            os.unlink(temporary)


def private_read(path):
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    with os.fdopen(fd) as source:
        info = os.fstat(source.fileno())
        require(stat.S_ISREG(info.st_mode) and info.st_size <= 64 * 1024,
                "Setup state must be a small regular file")
        require(info.st_uid == os.geteuid() and info.st_mode & 0o077 == 0,
                "Setup state must be owned by this user and owner-only")
        return json.load(source)


def run(command, *, label, stdin=None, env=None, allow_failure=False):
    # Do not echo commands, SQL, database URLs, subprocess diagnostics or secrets.
    try:
        result = subprocess.run(command, input=stdin, text=True, env=env,
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                cwd=Path(env["TMPDIR"]).parent if env and env.get("TMPDIR") else None,
                                timeout=120, check=False)
    except (OSError, subprocess.TimeoutExpired):
        raise SetupError(f"{label} failed or timed out; inspect the retained installation") from None
    if not allow_failure:
        require(result.returncode == 0, f"{label} failed (exit {result.returncode}); retained data was not reset")
    return result


def fingerprint(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def validated(args):
    require(os.geteuid() != 0, "Development preparation must run as an unprivileged user; no host installation is qualified")
    root = Path(args.root)
    require(root.is_absolute() and root == root.resolve(), "Use a canonical absolute installation root without symlinks")
    require(not any(c in str(root) for c in "\n\r\x00"), "Invalid installation path")
    require(len(str(root / "s")) < 90, "Choose a shorter root for the PostgreSQL Unix socket")
    require(root != Path.home() and len(root.parts) >= 4, "A dedicated installation subdirectory is required")
    require(1024 <= args.pg_port <= 65535 and 1024 <= args.n1_port <= 65535,
            "Use explicit unprivileged service ports")
    require(1 <= args.data_shards <= 16 and 0 <= args.parity_shards <= 16
            and args.data_shards + args.parity_shards <= 32, "Invalid test EC geometry")
    require(args.data_shards == 1 and args.parity_shards == 0,
            "Development preparation uses 1+0 only; independent mounted-member selection remains a production installer gate")
    tools = {"origin": Path(args.origin).resolve(strict=True), "n1": Path(args.n1).resolve(strict=True)}
    pg_bin = Path(args.pg_bin).resolve(strict=True)
    pg_share = Path(args.pg_share).resolve(strict=True)
    require(pg_share.is_dir(), "PostgreSQL shared resources are required in the offline tool bundle")
    for name in ["postgres", "initdb", "pg_ctl", "psql"]:
        tools[name] = (pg_bin / name).resolve(strict=True)
    for path in tools.values():
        require(path.is_file() and os.access(path, os.X_OK), "All three component executables must be available")
    environment = dict(os.environ, TMPDIR=str(root / "tmp"))
    if args.pg_library_dir:
        library = Path(args.pg_library_dir).resolve(strict=True)
        require(library.is_dir(), "Invalid PostgreSQL library directory")
        environment["LD_LIBRARY_PATH"] = str(library)
    # Pin the actual supplied executables on first preparation and every replay.
    identity = {name: {"path": str(path), "sha256": fingerprint(path)} for name, path in tools.items()}
    identity.update(pg_share=str(pg_share), pg_library_dir=environment.get("LD_LIBRARY_PATH"),
                    pg_port=args.pg_port, n1_port=args.n1_port,
                    data_shards=args.data_shards, parity_shards=args.parity_shards)
    return root, tools, pg_share, environment, identity


def sql(tools, root, port, statement, *, database="postgres", username=None, password=None):
    username = username or getpass.getuser()
    require(re.fullmatch(r"[a-z_][a-z0-9_-]{0,62}", username) is not None,
            "The local bootstrap account needs a safe PostgreSQL role name")
    environment = dict(os.environ, PGHOST=str(root / "s"), PGPORT=str(port), PGUSER=username,
                       PGDATABASE=database, PGPASSFILE=str(root / "no-host-password-file"),
                       PGSERVICEFILE=str(root / "no-host-service-file"), PGCONNECT_TIMEOUT="5", TMPDIR=str(root / "tmp"))
    # No inherited PGOPTIONS, service or password may redirect this operation.
    for key in ["PGOPTIONS", "PGSERVICE", "PGPASSWORD", "PGHOSTADDR"]:
        environment.pop(key, None)
    if password:
        environment["PGPASSWORD"] = password
    if "LD_LIBRARY_PATH" in tools:
        environment["LD_LIBRARY_PATH"] = tools["LD_LIBRARY_PATH"]
    return run([str(tools["psql"]), "-X", "-w", "-qAt", "--set=ON_ERROR_STOP=1"],
               label="Private PostgreSQL provisioning", stdin=statement, env=environment).stdout.strip()


def provision_database(tools, root, port, state):
    installation = state["installation"]
    # Only our private, journal-owned cluster is ever contacted. SQL literals here
    # are generated UUID/hex values or fixed names, not operator input.
    for role, key in [("mx_origin_migrate", "migration_password"), ("mx_origin_app", "runtime_password")]:
        password = state[key]
        require(re.fullmatch(r"[a-f0-9]{64}", password) is not None, "Invalid persisted credential; refusing to rotate it")
        sql(tools, root, port, f"""
DO $bootstrap$
BEGIN
 IF EXISTS(SELECT FROM pg_roles WHERE rolname='{role}') THEN
  IF NOT EXISTS(SELECT FROM pg_roles WHERE rolname='{role}' AND NOT rolsuper AND NOT rolcreatedb
    AND NOT rolcreaterole AND NOT rolreplication AND NOT rolbypassrls AND rolcanlogin
    AND shobj_description(oid,'pg_authid')='mx-origin:{installation}') THEN
   RAISE EXCEPTION 'role identity mismatch';
  END IF;
 ELSE
  CREATE ROLE {role} LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS
    PASSWORD '{password}';
  COMMENT ON ROLE {role} IS 'mx-origin:{installation}';
 END IF;
END $bootstrap$;
""")
    exists = sql(tools, root, port, "SELECT count(*) FROM pg_database WHERE datname='mx_origin';")
    if exists == "0":
        # CREATE DATABASE cannot be in a transaction. Persist intent first; a
        # replay may adopt only an empty DB owned by our marked migration role.
        state["database_creation_started"] = True
        private_json(root / "setup.json", state)
        sql(tools, root, port, "CREATE DATABASE mx_origin OWNER mx_origin_migrate TEMPLATE template0 ENCODING 'UTF8';")
    owner = sql(tools, root, port, "SELECT pg_get_userbyid(datdba) FROM pg_database WHERE datname='mx_origin';")
    require(owner == "mx_origin_migrate", "Existing database ownership does not match this installation")
    marker = sql(tools, root, port, "SELECT coalesce(shobj_description(oid,'pg_database'),'') FROM pg_database WHERE datname='mx_origin';")
    if not marker:
        require(state.get("database_creation_started"), "Unmarked database was not created by this setup")
        count = sql(tools, root, port, "SELECT count(*) FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname NOT LIKE 'pg_%' AND n.nspname<>'information_schema';", database="mx_origin")
        require(count == "0", "Unmarked database contains data; manual inspection is required")
        sql(tools, root, port, f"COMMENT ON DATABASE mx_origin IS 'mx-origin:{installation}';")
    else:
        require(marker == f"mx-origin:{installation}", "Database belongs to a different installation")
    sql(tools, root, port, "REVOKE ALL ON DATABASE mx_origin FROM PUBLIC; GRANT CONNECT ON DATABASE mx_origin TO mx_origin_app;")
    sql(tools, root, port, "REVOKE ALL ON SCHEMA public FROM PUBLIC;", database="mx_origin")


def connect_storage(root, tools, state, credentials, n1_config, budget, pg_port, n1_port, environment):
    """Enroll and verify the exact local owner while the private cluster is up."""
    endpoint = f"n1://127.0.0.1:{n1_port}"
    node_uid = state["installation"]
    variable = "EMX_N1_LOCAL_SECRET"
    secret = credentials["secret"]
    require(credentials["native_url"] == endpoint and re.fullmatch(r"[A-Za-z0-9_+/=-]{16,}", secret),
            "Generated N1 credentials do not match the selected loopback listener")
    node = {"uid": node_uid, "endpoint": endpoint, "fragment": credentials["fragment"],
            "credential_ref": f"env:{variable}", "ca_ref": None}
    pools = [{"pool_id": p["layout"]["id"], "generation": p["layout"]["generation"],
              "logical_budget_bytes": budget} for p in private_read(n1_config)["pools"]]
    require(len(pools) == 1, "Expected one setup-owned N1 pool")
    details = sql(tools, root, pg_port, f"""
        SELECT json_build_object('endpoint',endpoint,'fragment',fragment,'credential_ref',credential_ref,
            'state',state,'pools',(SELECT coalesce(json_agg(json_build_object('pool_id',pool_id,
              'generation',generation,'logical_budget_bytes',capacity_bytes)), '[]'::json)
              FROM mx_origin.storage_pools WHERE node_uid=n.uid))
        FROM mx_origin.storage_nodes n WHERE uid='{node_uid}'""", database="mx_origin")
    registered = json.loads(details) if details else None
    if registered is not None:
        require(all(registered[k] == node[k] for k in ("endpoint", "fragment", "credential_ref")),
                "Existing storage owner differs from the setup identity")
    if state.get("storage_connected") or (registered and registered["state"] == "active"):
        require(registered and registered["pools"] == pools, "Existing N1 pool differs from the setup journal")
        write_private(root / "config" / "n1-runtime.env", f"{variable}={secret}\n")
        return
    require(not registered or registered["state"] == "draining",
            "An operator changed the configured storage state; review it before continuing setup")
    write_private(root / "config" / "n1-runtime.env", f"{variable}={secret}\n")
    environment = dict(environment, **{variable: secret})
    enrol = root / "config" / "n1-enroll.json"
    activate = root / "config" / "n1-activate.json"
    runtime = root / "config" / "database-runtime.json"
    private_json(enrol, {"action": "enroll", "node": node, "pools": pools})
    with socket.socket() as probe:
        probe.settimeout(.3)
        require(probe.connect_ex(("127.0.0.1", n1_port)) != 0, "Stop the existing listener before setup enrolls N1")
    with (root / "n1-setup.log").open("ab") as log:
        engine = subprocess.Popen([tools["n1"], "serve", "--config", n1_config],
                                  cwd=root, env=environment, stdout=log, stderr=log)
        try:
            deadline = time.monotonic() + 15
            while True:
                require(engine.poll() is None and time.monotonic() < deadline,
                        "The setup-owned N1 service did not start")
                with socket.socket() as probe:
                    probe.settimeout(.3)
                    if probe.connect_ex(("127.0.0.1", n1_port)) == 0:
                        break
                time.sleep(.15)
            report = run([tools["origin"], "--origin-storage-configure", runtime, enrol],
                         label="Authenticated N1 enrollment", env=environment)
            revision = json.loads(report.stdout)["revision"]
            private_json(activate, {"action": "state", "node_uid": node_uid,
                                    "base_revision": revision, "state": "active"})
            run([tools["origin"], "--origin-storage-configure", runtime, activate],
                label="N1 placement activation", env=environment)
        finally:
            if engine.poll() is None:
                engine.terminate()
                try:
                    engine.wait(timeout=15)
                except subprocess.TimeoutExpired:
                    engine.kill()
                    engine.wait()


def prepare(args):
    root, tools, share, environment, identity = validated(args)
    budget = getattr(args, "n1_logical_budget_bytes", None)
    require(budget is None or 0 < budget < 2**63, "Choose an N1 logical budget between 1 and 2^63-1 bytes")
    storage = root / "storage"
    if args.n1_storage_root:
        storage = Path(args.n1_storage_root)
        require(storage.is_absolute() and storage == storage.resolve(strict=True)
                and not any(c in str(storage) for c in "\n\r\x00"),
                "Use a canonical absolute N1 storage root without symlinks")
        require(not storage.is_relative_to(root) and not root.is_relative_to(storage),
                "Use a dedicated N1 storage directory outside the installation root")
        info = storage.stat()
        require(stat.S_ISDIR(info.st_mode) and info.st_uid == os.geteuid() and info.st_mode & 0o077 == 0,
                "N1 storage root must be an existing owner-only directory")
    members = [storage / f"DISK{index:03d}" for index in range(args.data_shards + args.parity_shards)]
    if args.command == "plan":
        print(json.dumps({"product": PRODUCT, "root": str(root), "components": ["EMX", "PostgreSQL", "N1"],
                          "n1_members": [str(member) for member in members],
                          "n1_logical_budget_bytes": budget,
                          "writes_performed": False, "production_activation": False}, indent=2))
        return
    root.mkdir(mode=0o700, parents=False, exist_ok=True)
    require(root.stat().st_uid == os.geteuid() and root.stat().st_mode & 0o077 == 0,
            "Installation root must be owned by this user with mode 700")
    lock_fd = os.open(root / ".setup.lock", os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW, 0o600)
    with os.fdopen(lock_fd, "a+") as lock:
        require(stat.S_ISREG(os.fstat(lock.fileno()).st_mode), "Setup lock must be a regular file")
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise SetupError("Another setup owns this installation") from None
        journal = root / "setup.json"
        if journal.exists():
            state = private_read(journal)
            require(state.get("format") == FORMAT and state.get("product") == PRODUCT
                    and state.get("tools") == identity and state.get("root") == str(root),
                    "Existing installation identity/tools differ; no upgrade or reinitialization was attempted")
            require(state.get("n1_storage_root", str(root / "storage")) == str(storage),
                    "N1 storage root differs from this installation's journal")
        else:
            require(set(p.name for p in root.iterdir()) == {".setup.lock"},
                    "Refusing to adopt a nonempty or unmarked installation directory")
            require(not args.n1_storage_root or not any(storage.iterdir()),
                    "Refusing to adopt a nonempty N1 storage directory")
            state = {"format": FORMAT, "product": PRODUCT, "root": str(root), "tools": identity,
                     "installation": str(uuid.uuid4()), "migration_password": secrets.token_hex(32),
                     "runtime_password": secrets.token_hex(32), "prepared": False}
            if args.n1_storage_root:
                state["n1_storage_root"] = str(storage)
            private_json(journal, state)
        require(str(uuid.UUID(state["installation"])) == state["installation"],
                "Invalid installation identity; refusing database provisioning")
        if budget is not None:
            require(state.get("n1_logical_budget_bytes", budget) == budget,
                    "The setup budget differs from its journal; use storage configuration to change an enrolled pool")
            if "n1_logical_budget_bytes" not in state:
                state["n1_logical_budget_bytes"] = budget
                private_json(journal, state)
        directories = [root / name for name in ["tmp", "s", "n1", "config", "service-templates"]]
        if not args.n1_storage_root:
            directories.append(storage)
        for directory in directories:
            require(not directory.is_symlink(), "Installation directories cannot be symlinks")
            directory.mkdir(mode=0o700, exist_ok=True)
        status = run([str(tools["origin"]), "--origin-status"], label="Origin identity check", env=environment)
        require(json.loads(status.stdout).get("product") == PRODUCT, "The executable is not EMX")
        version = run([str(tools["postgres"]), "--version"], label="PostgreSQL version check", env=environment)
        require(re.search(r"PostgreSQL\) (1[6-9]|[2-9][0-9])\.", version.stdout) is not None,
                "This preparation requires a PostgreSQL 16+ tool bundle")
        pgdata = root / "postgres"
        require(not pgdata.is_symlink(), "PostgreSQL data cannot be a symlink")
        if not (pgdata / "PG_VERSION").exists():
            require(not pgdata.exists() or not any(pgdata.iterdir()),
                    "Partial/unrecognized PostgreSQL data retained; refusing initdb")
            run([str(tools["initdb"]), "-D", str(pgdata), "-L", str(share),
                 "--username", getpass.getuser(), "--auth-local=peer", "--auth-host=reject",
                 "--no-locale", "--encoding=UTF8"], label="Private PostgreSQL initialization", env=environment)
        existing = run([str(tools["pg_ctl"]), "-D", str(pgdata), "status"],
                       label="Private PostgreSQL stopped-state check", env=environment, allow_failure=True)
        require(existing.returncode == 3, "Private PostgreSQL must be stopped before preparation/replay; no live service was modified")
        auto_configuration = pgdata / "postgresql.auto.conf"
        require(not auto_configuration.is_symlink() and all(not line.strip() or line.lstrip().startswith("#")
                for line in auto_configuration.read_text().splitlines()),
                "PostgreSQL has external automatic overrides; review instead of silently overriding them")
        # An interrupted setup may have left a valid cluster, never a reason to
        # initialize it again. Generated policy is replaceable; data is not.
        policy = ("local mx_origin mx_origin_app scram-sha-256\n"
                  "local mx_origin mx_origin_migrate scram-sha-256\n"
                  f"local all {getpass.getuser()} peer\nlocal all all reject\n"
                  "host all all 0.0.0.0/0 reject\nhost all all ::/0 reject\n")
        hba = root / "config" / "pg_hba.conf"
        write_private(hba, policy)
        # Persist policy in the cluster: a plain pg_ctl/systemd restart must not
        # revert to port 5432, host sockets, TCP or initdb's broad peer rule.
        def pg_literal(value):
            return "'" + str(value).replace("\\", "\\\\").replace("'", "''") + "'"
        write_private(pgdata / "postgresql.conf", "# Generated Origin-only development policy\n"
            "listen_addresses = ''\n" + f"port = {args.pg_port}\n"
            f"unix_socket_directories = {pg_literal(root / 's')}\n"
            f"hba_file = {pg_literal(hba)}\n"
            "max_connections = 40\nshared_buffers = '64MB'\nunix_socket_permissions = 0700\n"
            "fsync = on\nsynchronous_commit = on\nfull_page_writes = on\npassword_encryption = 'scram-sha-256'\n")
        attempted_start = False
        try:
            attempted_start = True
            run([str(tools["pg_ctl"]), "-D", str(pgdata), "-w", "-t", "30", "-l", str(root / "postgres.log"),
                 "start"], label="Private PostgreSQL start", env=environment)
            sql_tools = dict(tools)
            if "LD_LIBRARY_PATH" in environment:
                sql_tools["LD_LIBRARY_PATH"] = environment["LD_LIBRARY_PATH"]
            provision_database(sql_tools, root, args.pg_port, state)
            socket = quote(str(root / "s"), safe="")
            url = f"postgresql://mx_origin_migrate:{state['migration_password']}@127.0.0.1/mx_origin?host={socket}&port={args.pg_port}"
            private_json(root / "config" / "database-setup.json", {"url": url, "local_plaintext": True,
                         "ca_file": None, "runtime_role": "mx_origin_app"})
            run([str(tools["origin"]), "--origin-database-prepare", str(root / "config" / "database-setup.json")],
                label="Origin schema preparation and runtime grants", env=environment)
            application_url = url.replace("mx_origin_migrate:" + state["migration_password"],
                                          "mx_origin_app:" + state["runtime_password"])
            private_json(root / "config" / "database-runtime.json", {"url": application_url,
                         "local_plaintext": True, "ca_file": None, "max_connections": 8})
            run([str(tools["origin"]), "--origin-database-check", str(root / "config" / "database-runtime.json")],
                label="Origin runtime schema/role verification", env=environment)
            actual = sql(sql_tools, root, args.pg_port, "SELECT product FROM mx_origin.identity;",
                         database="mx_origin", username="mx_origin_app", password=state["runtime_password"])
            require(actual == PRODUCT, "Application database authentication/schema identity check failed")
            n1_config = root / "n1" / "n1.json"
            if not n1_config.exists():
                require(not state.get("n1_initialization_started"),
                        "N1 initialization was interrupted; inspect it instead of reenrolling members")
                for member in members:
                    require(not member.exists(), "N1 requires new designated member directories")
                    member.mkdir(mode=0o700)
                state["n1_initialization_started"] = True
                private_json(journal, state)
                command = [str(tools["n1"]), "init", "--config", str(n1_config),
                           "--data-shards", str(args.data_shards), "--parity-shards", str(args.parity_shards),
                           "--native-address", f"127.0.0.1:{args.n1_port}", "--fragment", "mx_origin"]
                for member in members:
                    command += ["--member", str(member)]
                run(command, label="Independent N1 enrollment", env=environment)
            if args.n1_storage_root:
                pools = private_read(n1_config).get("pools", [])
                require(len(pools) == 1 and pools[0].get("roots") == [str(member) for member in members],
                        "N1 configuration does not match the journaled member locations")
            # Replays validate the enrolled members; they never run init again.
            run([str(tools["n1"]), "check", "--config", str(n1_config)], label="N1 offline member validation", env=environment)
            credentials = private_read(n1_config.with_suffix(".credentials.json"))
            require(credentials.get("fragment") == "mx_origin" and credentials.get("secret"),
                    "N1 generated credentials are incomplete")
            private_json(root / "config" / "n1-runtime.json", {"native_url": credentials["native_url"],
                         "fragment": credentials["fragment"], "secret": credentials["secret"]})
            if budget is not None:
                connect_storage(root, sql_tools, state, credentials, n1_config, budget,
                                args.pg_port, args.n1_port, environment)
                state["storage_connected"] = True
            # Service templates are intentionally NOT copied to /etc, enabled or
            # started. Dedicated users/mount ordering/activation need qualification.
            render_services(root, tools, pgdata, storage)
            state["prepared"] = True
            private_json(journal, state)
        finally:
            if attempted_start:
                run([str(tools["pg_ctl"]), "-D", str(pgdata), "-w", "-t", "30", "-m", "fast", "stop"],
                    label="Private PostgreSQL shutdown", env=environment)
        print(json.dumps({"product": PRODUCT, "prepared": True, "components": ["EMX", "PostgreSQL", "N1"],
                          "storage_connected": state.get("storage_connected", False),
                          "services_started": False, "production_activation": False,
                          "warning": "Development preparation only; application integration and host installation are held."}, indent=2))


def write_private(path, value):
    # Reuse the same atomic/durable algorithm without rendering a JSON string.
    fd, temporary = tempfile.mkstemp(prefix=".setup-", dir=path.parent)
    try:
        with os.fdopen(fd, "w") as output:
            output.write(value)
            output.flush()
            os.fsync(output.fileno())
        os.replace(temporary, path)
        directory = os.open(path.parent, os.O_RDONLY | os.O_DIRECTORY)
        try:
            os.fsync(directory)
        finally:
            os.close(directory)
    finally:
        if os.path.exists(temporary):
            os.unlink(temporary)


def render_services(root, tools, pgdata, storage):
    # These are review templates, not production units. Runtime database checking
    # does not establish complete configuration, OS ownership or service ordering.
    commands = {"postgres": f"{tools['postgres']} -D {pgdata}",
                "n1": f"{tools['n1']} serve --config {root / 'n1/n1.json'}",
                "app": str(tools["origin"])}
    for component, command in commands.items():
        service_user = {"postgres": "mx-origin-db", "n1": "mx-origin-storage", "app": "mx-origin"}[component]
        mounts = f"RequiresMountsFor={root}\n"
        if component == "n1" and storage != root / "storage":
            mounts += f"RequiresMountsFor={json.dumps(str(storage).replace('%', '%%'), ensure_ascii=False)}\n"
        template = (f"# REVIEW ONLY: not an activated or qualified service\n[Unit]\n"
                    f"Description=EMX {component} (development preparation)\n"
                    f"{mounts}[Service]\nType=simple\n"
                    f"User={service_user}\nWorkingDirectory={root}\nExecStart={command}\nRestart=on-failure\n"
                    "UMask=0077\nNoNewPrivileges=yes\n[Install]\nWantedBy=multi-user.target\n")
        write_private(root / "service-templates" / f"mx-origin-{component}.service.in", template)


def parser():
    result = argparse.ArgumentParser(description=__doc__)
    result.add_argument("command", choices=["plan", "prepare"], help="plan writes nothing; prepare uses the chosen directories")
    result.add_argument("--root", required=True)
    result.add_argument("--n1-storage-root", help="Dedicated existing empty directory for first enrollment; defaults to ROOT/storage")
    result.add_argument("--n1-logical-budget-bytes", type=int, help="Register and activate the native pool with this explicit logical capacity")
    result.add_argument("--origin", required=True)
    result.add_argument("--n1", required=True)
    result.add_argument("--pg-bin", required=True)
    result.add_argument("--pg-share", required=True)
    result.add_argument("--pg-library-dir")
    result.add_argument("--pg-port", type=int, default=5433)
    result.add_argument("--n1-port", type=int, default=19001)
    result.add_argument("--data-shards", type=int, default=1)
    result.add_argument("--parity-shards", type=int, default=0)
    return result


if __name__ == "__main__":
    os.umask(0o077)
    try:
        prepare(parser().parse_args())
    except (SetupError, OSError, ValueError, KeyError) as error:
        # OSError/JSON details might include private paths/values. Only our
        # deliberately bounded operator messages may be printed.
        print(f"Origin preparation: {error if isinstance(error, SetupError) else 'invalid or inaccessible installation data; inspect locally'}", file=sys.stderr)
        sys.exit(1)
