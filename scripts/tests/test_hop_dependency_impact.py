import importlib.util
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location("hop_dependency_impact", Path(__file__).parents[1] / "hop_dependency_impact.py")
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


def file(path, status, children=(), **kwargs):
    return {"path": path, "status": status,
            "dependencies": [{"path": child, "action": "run"} for child in children],
            **kwargs}


class DependencyImpactTest(unittest.TestCase):
    def test_diamond_deduplicates_and_preserves_other_causes(self):
        report = {"files": [
            file("leaf.hpl", "unsupported", needs=["missing transform"]),
            file("other.hpl", "partial"),
            file("left.hwf", "partial", ["leaf.hpl", "leaf.hpl", "other.hpl"], needs=["other local reason"]),
            file("right.hwf", "partial", ["leaf.hpl"]),
            file("root.hwf", "partial", ["left.hwf", "right.hwf"], warnings=["undefined variable"]),
            file("ready.hwf", "ready", ["leaf.hpl"]),
            file("external.hwf", "partial", ["not-analyzed.hpl"]),
        ], "unreadable": [{"path": "bad.hpl"}]}
        result = module.dependency_impact(report)
        leaf = next(c for c in result["candidates"] if c["path"] == "leaf.hpl")
        self.assertFalse(leaf["in_cycle"])
        self.assertEqual(leaf["affected_parent_count"], 3)
        self.assertEqual(leaf["direct_parents"], ["left.hwf", "right.hwf"])
        parents = {p["path"]: p for p in leaf["affected_parents"]}
        self.assertEqual(parents["left.hwf"]["other_direct_blockers"], ["other.hpl"])
        self.assertEqual(parents["left.hwf"]["local_needs"], ["other local reason"])
        self.assertEqual(parents["root.hwf"]["warnings"], ["undefined variable"])
        self.assertEqual(result["unreadable_files"], 1)
        self.assertEqual(result["unresolved_graph_edges"][0]["path"], "not-analyzed.hpl")
        self.assertIn("potential impact, not proven imports", module.markdown(result))

    def test_cycles_terminate_and_do_not_count_self(self):
        report = {"files": [file("a", "partial", ["b"]), file("b", "partial", ["a"]), file("c", "partial", ["a"])], "unreadable": []}
        result = module.dependency_impact(report)
        a = next(c for c in result["candidates"] if c["path"] == "a")
        self.assertEqual([p["path"] for p in a["affected_parents"]], ["b", "c"])
        self.assertTrue(a["in_cycle"])
        self.assertTrue(next(c for c in result["candidates"] if c["path"] == "b")["in_cycle"])
        self.assertNotIn("a", a["direct_parents"])

    def test_rejects_duplicate_paths_and_unknown_statuses(self):
        with self.assertRaisesRegex(ValueError, "duplicate"):
            module.dependency_impact({"files": [file("a", "ready"), file("a", "ready")]})
        with self.assertRaisesRegex(ValueError, "unknown status"):
            module.dependency_impact({"files": [file("a", "unexpected")]})

    def test_self_cycle_is_reported_without_counting_itself(self):
        result = module.dependency_impact({"files": [file("self", "partial", ["self"]) ]})
        self.assertTrue(result["candidates"][0]["in_cycle"])
        self.assertEqual(result["candidates"][0]["affected_parent_count"], 0)


if __name__ == "__main__":
    unittest.main()
