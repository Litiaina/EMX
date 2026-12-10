"""Run with PYTHONDONTWRITEBYTECODE=1 and TMPDIR on the designated test HDD."""
import argparse
import contextlib
import importlib.util
import io
import json
import os
from pathlib import Path
import stat
import subprocess
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("origin_setup", Path(__file__).with_name("origin_setup.py"))
setup = importlib.util.module_from_spec(spec)
spec.loader.exec_module(setup)


class SetupGuards(unittest.TestCase):
    def setUp(self):
        # Unix socket limits apply to this fixture too. Keep the generated name
        # short without moving test output away from the operator's HDD TMPDIR.
        self.folder = tempfile.TemporaryDirectory(prefix="os-")
        self.addCleanup(self.folder.cleanup)
        self.base = Path(self.folder.name).resolve()
        self.assertLess(len(str(self.base / "install" / "s")), 90,
                        "Set TMPDIR to a shorter directory on the mounted test HDD")
        self.tools = self.base / "tools"
        self.tools.mkdir()
        for name in ["origin", "n1", "postgres", "initdb", "pg_ctl", "psql"]:
            path = self.tools / name
            path.write_text("#!/bin/sh\nexit 0\n")
            path.chmod(0o700)
        self.args = argparse.Namespace(command="plan", root=str(self.base / "install"),
                    origin=str(self.tools / "origin"), n1=str(self.tools / "n1"),
                    pg_bin=str(self.tools), pg_share=str(self.tools), pg_library_dir=None,
                    pg_port=5433, n1_port=19001, data_shards=1, parity_shards=0, n1_storage_root=None)

    def test_plan_is_read_only(self):
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            setup.prepare(self.args)
        self.assertFalse(Path(self.args.root).exists())
        self.assertFalse(json.loads(output.getvalue())["writes_performed"])

    def test_plan_displays_explicit_member_without_creating_it(self):
        storage = self.base / "n1-objects"
        storage.mkdir(mode=0o700)
        self.args.n1_storage_root = str(storage)
        with contextlib.redirect_stdout(io.StringIO()) as output:
            setup.prepare(self.args)
        self.assertEqual(json.loads(output.getvalue())["n1_members"], [str(storage / "DISK000")])
        self.assertFalse(list(storage.iterdir()))
        self.assertFalse(Path(self.args.root).exists())

    def test_existing_external_storage_is_preserved(self):
        storage = self.base / "existing-storage"
        storage.mkdir(mode=0o700)
        (storage / "keep").write_text("existing data")
        self.args.n1_storage_root = str(storage)
        self.args.command = "prepare"
        with self.assertRaisesRegex(setup.SetupError, "nonempty N1 storage"):
            setup.prepare(self.args)
        self.assertFalse((Path(self.args.root) / "postgres").exists())
        self.assertEqual((storage / "keep").read_text(), "existing data")

    def test_private_journal_atomic_and_owner_only(self):
        path = self.base / "state.json"
        setup.private_json(path, {"phase": "first"})
        self.assertEqual(stat.S_IMODE(path.stat().st_mode), 0o600)
        setup.private_json(path, {"phase": "second"})
        self.assertEqual(setup.private_read(path), {"phase": "second"})
        self.assertFalse(list(self.base.glob(".setup-*")))

    def test_private_state_rejects_symlink_and_public_mode(self):
        path = self.base / "state.json"
        setup.private_json(path, {"secret": "PRIVATE"})
        alias = self.base / "alias.json"
        alias.symlink_to(path)
        with self.assertRaises(OSError):
            setup.private_read(alias)
        path.chmod(0o644)
        with self.assertRaises(setup.SetupError):
            setup.private_read(path)

    def test_unmarked_data_is_not_adopted_or_removed(self):
        root = Path(self.args.root)
        root.mkdir(mode=0o700)
        sentinel = root / "existing.db"
        sentinel.write_bytes(b"KEEP THIS")
        self.args.command = "prepare"
        with self.assertRaisesRegex(setup.SetupError, "nonempty or unmarked"):
            setup.prepare(self.args)
        self.assertEqual(sentinel.read_bytes(), b"KEEP THIS")

    def test_preparation_lock_prevents_concurrent_installers(self):
        root = Path(self.args.root)
        root.mkdir(mode=0o700)
        with (root / ".setup.lock").open("a+") as lock:
            setup.fcntl.flock(lock, setup.fcntl.LOCK_EX | setup.fcntl.LOCK_NB)
            self.args.command = "prepare"
            with self.assertRaisesRegex(setup.SetupError, "Another setup"):
                setup.prepare(self.args)

    def test_changed_artifact_cannot_reinitialize(self):
        root = Path(self.args.root)
        root.mkdir(mode=0o700)
        setup.private_json(root / "setup.json", {"format": setup.FORMAT, "product": setup.PRODUCT,
                           "root": str(root), "tools": {}, "prepared": True})
        self.args.command = "prepare"
        with self.assertRaisesRegex(setup.SetupError, "identity/tools differ"):
            setup.prepare(self.args)
        self.assertFalse((root / "postgres").exists())

    def test_symlink_root_is_refused(self):
        alias = self.base / "alias"
        alias.symlink_to(self.tools)
        self.args.root = str(alias)
        with self.assertRaisesRegex(setup.SetupError, "without symlinks"):
            setup.validated(self.args)

    def test_remote_or_privileged_ports_and_bad_geometry_refused(self):
        for property, value in [("pg_port", 0), ("n1_port", 443), ("data_shards", 0), ("parity_shards", 33)]:
            original = getattr(self.args, property)
            setattr(self.args, property, value)
            with self.assertRaises(setup.SetupError):
                setup.validated(self.args)
            setattr(self.args, property, original)

    def test_overlong_postgresql_socket_path_is_refused(self):
        self.args.root = str(self.base / ("x" * 96))
        with self.assertRaisesRegex(setup.SetupError, "shorter root"):
            setup.validated(self.args)

    def test_subprocess_errors_do_not_echo_private_output(self):
        with self.assertRaises(setup.SetupError) as caught:
            setup.run(["/bin/sh", "-c", "echo PRIVATE_PASSWORD; exit 1"], label="Database operation")
        self.assertNotIn("PRIVATE_PASSWORD", str(caught.exception))

    def test_no_activation_command_is_available(self):
        with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            setup.parser().parse_args(["activate"])


@unittest.skipUnless(os.environ.get("MX_ORIGIN_SETUP_TEST_CONFIRM") == "isolated-three-components",
                     "requires real disposable PostgreSQL and N1 binaries on the designated HDD")
class RealPreparation(unittest.TestCase):
    def test_real_three_component_setup_replays_without_reset(self):
        root = Path(os.environ["MX_ORIGIN_SETUP_TEST_ROOT"]).resolve()
        self.assertTrue(str(root).startswith("/mnt/HDD1TB001/mx-origin-tests/"))
        args = argparse.Namespace(command="prepare", root=str(root), origin=os.environ["MX_ORIGIN_SETUP_ORIGIN"],
            n1=os.environ["MX_ORIGIN_SETUP_N1"], pg_bin=os.environ["MX_ORIGIN_SETUP_PG_BIN"],
            pg_share=os.environ["MX_ORIGIN_SETUP_PG_SHARE"], pg_library_dir=os.environ["MX_ORIGIN_SETUP_PG_LIB"],
            pg_port=49233, n1_port=49243, data_shards=1, parity_shards=0,
            n1_storage_root=os.environ.get("MX_ORIGIN_SETUP_TEST_N1_STORAGE_ROOT"),
            n1_logical_budget_bytes=2 ** 30)
        original_run = setup.run
        def interrupted(command, *, label, **kwargs):
            if label == "Origin schema preparation and runtime grants":
                raise setup.SetupError("Injected interruption after database/role creation")
            return original_run(command, label=label, **kwargs)
        with patch.object(setup, "run", interrupted), contextlib.redirect_stdout(io.StringIO()):
            with self.assertRaisesRegex(setup.SetupError, "Injected interruption"):
                setup.prepare(args)
        partial_state = setup.private_read(root / "setup.json")
        original_version_inode = (root / "postgres/PG_VERSION").stat().st_ino
        with contextlib.redirect_stdout(io.StringIO()):
            setup.prepare(args)
        state = setup.private_read(root / "setup.json")
        credentials = setup.private_read(root / "n1/n1.credentials.json")
        n1_bytes = (root / "n1/n1.json").read_bytes()
        if args.n1_storage_root:
            storage = Path(args.n1_storage_root)
            self.assertNotEqual(root.stat().st_dev, storage.stat().st_dev)
            self.assertEqual(json.loads(n1_bytes)["pools"][0]["roots"], [str(storage / "DISK000")])
            self.assertFalse((root / "storage").exists())
            template = (root / "service-templates/mx-origin-n1.service.in").read_text()
            self.assertIn(f'RequiresMountsFor="{storage}"', template)
            with patch.object(args, "n1_storage_root", None):
                with self.assertRaisesRegex(setup.SetupError, "N1 storage root differs"):
                    setup.prepare(args)
        version_inode = (root / "postgres/PG_VERSION").stat().st_ino
        self.assertTrue(state["prepared"])
        self.assertTrue(state["storage_connected"])
        self.assertTrue(state["runtime_password"] == partial_state["runtime_password"], "Runtime credential was unexpectedly rotated")
        self.assertTrue(state["migration_password"] == partial_state["migration_password"], "Migration credential was unexpectedly rotated")
        self.assertEqual((root / "postgres/PG_VERSION").stat().st_ino, original_version_inode)
        self.assertEqual(setup.private_read(root / "config/database-runtime.json")["max_connections"], 8)
        _, actual_tools, _, environment, _ = setup.validated(args)
        actual_tools["LD_LIBRARY_PATH"] = args.pg_library_dir
        def check_runtime():
            setup.run([str(actual_tools["pg_ctl"]), "-D", str(root / "postgres"), "-w", "-t", "30",
                       "-l", str(root / "postgres.log"), "start"], label="Test restart", env=environment)
            try:
                runtime = dict(database="mx_origin", username="mx_origin_app", password=state["runtime_password"])
                self.assertEqual(setup.sql(actual_tools, root, args.pg_port, "SHOW listen_addresses;", **runtime), "")
                self.assertEqual(setup.sql(actual_tools, root, args.pg_port, "SHOW port;", **runtime), str(args.pg_port))
                self.assertEqual(setup.sql(actual_tools, root, args.pg_port,
                    "SELECT count(*) FROM mx_origin.storage_nodes;", **runtime), "1")
                self.assertEqual(setup.sql(actual_tools, root, args.pg_port,
                    "SELECT state||':'||capacity_bytes FROM mx_origin.storage_nodes n "
                    "JOIN mx_origin.storage_pools p ON n.uid = p.node_uid;", **runtime), "active:1073741824")
                for denied in ["CREATE TABLE mx_origin.forbidden(id integer);", "CREATE TABLE public.forbidden(id integer);",
                               "UPDATE mx_origin.identity SET product=product;", "CREATE ROLE forbidden;", "CREATE DATABASE forbidden;"]:
                    with self.assertRaises(setup.SetupError):
                        setup.sql(actual_tools, root, args.pg_port, denied, **runtime)
                with self.assertRaises(setup.SetupError):
                    setup.sql(actual_tools, root, args.pg_port, "SELECT 1;", database="mx_origin",
                              username="mx_origin_app", password="wrong-password")
            finally:
                setup.run([str(actual_tools["pg_ctl"]), "-D", str(root / "postgres"), "-w", "-t", "30", "-m", "fast", "stop"],
                          label="Test shutdown", env=environment)
        check_runtime()
        with contextlib.redirect_stdout(io.StringIO()):
            setup.prepare(args)
        check_runtime()
        self.assertTrue(setup.private_read(root / "setup.json") == state, "Setup identity/credentials changed")
        self.assertTrue(setup.private_read(root / "n1/n1.credentials.json") == credentials, "N1 identity/credentials changed")
        self.assertEqual((root / "n1/n1.json").read_bytes(), n1_bytes)
        self.assertEqual((root / "postgres/PG_VERSION").stat().st_ino, version_inode)
        tools = Path(args.pg_bin)
        env = dict(os.environ, LD_LIBRARY_PATH=args.pg_library_dir, TMPDIR=str(root / "tmp"))
        status = subprocess.run([str(tools / "pg_ctl"), "-D", str(root / "postgres"), "status"], env=env,
                                capture_output=True, text=True)
        self.assertEqual(status.returncode, 3, "Preparation must stop only the server it started")
        print(f"Real Origin + PostgreSQL + N1 preparation, injected interruption/resume, runtime authentication/DDL denial, sentinel preservation and replay passed at {root}; services remain stopped. Not production installation qualification.")


if __name__ == "__main__":
    os.umask(0o077)
    unittest.main()
