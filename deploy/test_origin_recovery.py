import os
import tempfile
import unittest
import uuid
from pathlib import Path
from unittest.mock import patch

import origin_recovery as recovery
from origin_setup import SetupError, private_json


class RecoveryGuards(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)

    def test_changed_archive_fails_before_connecting_to_a_target(self):
        archive = self.root / recovery.DUMP
        archive.touch(mode=0o600)
        digest = recovery.fingerprint(archive)
        private_json(self.root / recovery.MANIFEST, {
            "format": recovery.FORMAT, "product": recovery.PRODUCT,
            "database_sha256": digest,
        })
        archive.write_bytes(b"changed archive bytes")
        with patch.object(recovery, "Postgres") as pg:
            with self.assertRaisesRegex(SetupError, "archive checksum mismatch"):
                recovery.restore({}, self.root)
            pg.assert_not_called()

    def test_backup_requires_all_enrolled_owners_exactly_once(self):
        ids = [str(uuid.uuid4()), str(uuid.uuid4())]
        owners = [{"uid": uid} for uid in ids]
        inventory = {"nodes": owners}
        recovery.require_matching_nodes(inventory, recovery.by_uid(owners))
        with self.assertRaisesRegex(SetupError, "exactly the enrolled"):
            recovery.require_matching_nodes(inventory, recovery.by_uid(owners[:1]))
        with self.assertRaisesRegex(SetupError, "duplicate storage owner"):
            recovery.by_uid([owners[0], owners[0]])

    def test_n1_config_matches_pinned_pool_and_fragment(self):
        pool = ["ab" * 16, 10, 1, 1, 4096]
        owner = {"fragment": "workspace", "pools": [pool]}
        node = {"config": str(self.root / "n1.json")}
        config = {"fragments": [{"alias": "workspace"}], "pools": [
            {"layout": dict(zip(
                ("id", "generation", "data_shards", "parity_shards", "block_bytes"),
                pool, strict=True,
            ))}
        ]}
        private_json(Path(node["config"]), config)
        self.assertEqual(recovery.matching_config(owner, node), Path(node["config"]))
        config["pools"][0]["layout"]["generation"] += 1
        private_json(Path(node["config"]), config)
        with self.assertRaisesRegex(SetupError, "match the enrolled pools"):
            recovery.matching_config(owner, node)

    def test_target_cannot_be_nonempty_or_a_symlink(self):
        member = self.root / "member"
        member.mkdir()
        (member / "existing").write_text("preserve me")
        node = {"members": [str(member)], "output_config": str(self.root / "n1.json"),
                "repository": str(self.root / "repository")}
        with self.assertRaisesRegex(SetupError, "distinct, empty"):
            recovery.restore_targets({"node": node}, self.root / "bundle")
        self.assertEqual((member / "existing").read_text(), "preserve me")
        link = self.root / "member-link"
        os.symlink(member, link)
        node["members"] = [str(link)]
        with self.assertRaisesRegex(SetupError, "canonical"):
            recovery.restore_targets({"node": node}, self.root / "bundle")

    def test_started_target_preserves_its_physical_binding_on_retry(self):
        member = self.root / "member"
        member.mkdir()
        node = {"members": [str(member)], "output_config": str(self.root / "n1.json"),
                "repository": str(self.root / "repository")}
        bundle = self.root / "bundle"
        initial = recovery.restore_targets({"node": node}, bundle)
        (member / recovery.N1_RESTORE_FENCE).touch()
        self.assertEqual(recovery.restore_targets({"node": node}, bundle, ["node"]), initial)
        member.rename(self.root / "original-member")
        member.mkdir()
        self.assertNotEqual(recovery.restore_targets({"node": node}, bundle, ["node"]), initial)
