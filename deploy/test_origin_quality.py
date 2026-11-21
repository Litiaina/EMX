import json
import unittest
from check_origin_quality import diagnostics


class CompilerQualityTests(unittest.TestCase):
    def summarize(self, *events):
        return diagnostics(json.dumps(e) for e in events)

    def test_empty_or_incomplete_output_cannot_pass(self):
        self.assertFalse(diagnostics([])["completed"])
        self.assertFalse(diagnostics(["not cargo JSON"])["completed"])

    def test_warning_is_retained_despite_cargo_success(self):
        status = self.summarize(
            {"reason": "compiler-message", "message": {"level": "warning"}},
            {"reason": "build-finished", "success": True},
        )
        self.assertEqual(status, {"warnings": 1, "errors": 0, "completed": True})

    def test_failed_build_is_not_a_clean_build(self):
        status = self.summarize(
            {"reason": "compiler-message", "message": {"level": "error"}},
            {"reason": "build-finished", "success": False},
        )
        self.assertEqual(status, {"warnings": 0, "errors": 1, "completed": False})

    def test_notes_are_not_warnings(self):
        status = self.summarize(
            {"reason": "compiler-message", "message": {"level": "note"}},
            {"reason": "build-finished", "success": True},
        )
        self.assertEqual(status, {"warnings": 0, "errors": 0, "completed": True})


if __name__ == "__main__":
    unittest.main()
