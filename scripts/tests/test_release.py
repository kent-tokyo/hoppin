import io
import struct
import sys
import unittest
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import check_wheel_tls  # noqa: E402
import release_gate  # noqa: E402
import release_pypi  # noqa: E402
import release_status  # noqa: E402

V = '1.2.3'
WHEELS = [f'hoppin-{V}-cp39-abi3-{tag}.whl' for tag in release_pypi.PLATFORMS]
SDIST = f'hoppin-{V}.tar.gz'


def job(name, conclusion='success', runner='r', status='completed'):
    return {'name': name, 'conclusion': conclusion, 'runner_name': runner, 'status': status}


class Gate(unittest.TestCase):
    def test_every_job_passed(self):
        jobs = [job('test (ubuntu-latest)'), job('wheels / wheel (macos)'),
                job('release gate', None, status='in_progress')]
        self.assertTrue(release_gate.decide(jobs, 1)[0])

    def test_a_failure_stops_every_attempt(self):
        jobs = [job('wheels / wheel (linux-x86_64)', 'failure'), job('wheels / wheel (macos)', 'cancelled', '')]
        for attempt in (1, 3, 4):
            self.assertFalse(release_gate.decide(jobs, attempt)[0])

    def test_a_missing_wheel_runner_waits_then_goes_ahead(self):
        jobs = [job('wheels / wheel (macos)', 'cancelled', ''), job('wheels / wheel (macos-intel test)', 'skipped', '')]
        self.assertFalse(release_gate.decide(jobs, 2)[0])
        self.assertTrue(release_gate.decide(jobs, 3)[0])
        self.assertFalse(release_gate.decide(jobs, 9, partial_from=0)[0])

    def test_the_rust_tests_are_never_left_out(self):
        jobs = [job('test (macos-15-intel)', 'cancelled', None)]
        self.assertFalse(release_gate.decide(jobs, 4)[0])


class Upload(unittest.TestCase):
    def test_all_wheels_take_the_source_distribution_along(self):
        upload, runners = release_pypi.plan([*WHEELS, SDIST], set())
        self.assertEqual(upload, sorted([*WHEELS, SDIST]))
        self.assertEqual(runners, ['ubuntu-latest', 'ubuntu-24.04-arm', 'macos-15-intel', 'windows-latest'])

    def test_no_source_distribution_while_a_wheel_is_missing(self):
        built = [WHEELS[0], WHEELS[1], WHEELS[4], SDIST]
        upload, runners = release_pypi.plan(built, set())
        self.assertNotIn(SDIST, upload)
        self.assertEqual(runners, ['ubuntu-latest', 'ubuntu-24.04-arm', 'windows-latest'])

    def test_the_late_wheels_complete_the_version(self):
        first = {WHEELS[0], WHEELS[1], WHEELS[4]}
        upload, runners = release_pypi.plan([*WHEELS, SDIST], first)
        self.assertEqual(upload, sorted([WHEELS[2], WHEELS[3], SDIST]))
        self.assertEqual(runners, ['macos-15-intel'])
        self.assertEqual(release_pypi.plan([*WHEELS, SDIST], {*WHEELS, SDIST}), ([], []))

    def test_platform_names(self):
        self.assertEqual(release_pypi.platform(
            'hoppin-1.2.3-cp39-abi3-manylinux_2_17_x86_64.manylinux_2_28_x86_64.whl'), 'manylinux_2_28_x86_64')
        self.assertEqual(release_pypi.platform('hoppin-1.2.3-cp39-abi3-macosx_12_0_arm64.whl'), 'macosx_11_0_arm64')
        self.assertIsNone(release_pypi.platform(SDIST))
        with self.assertRaises(ValueError):
            release_pypi.platform('hoppin-1.2.3-cp39-abi3-win_arm64.whl')


class Names(unittest.TestCase):
    def test_only_this_versions_files(self):
        self.assertEqual(release_pypi.unexpected([*WHEELS, SDIST], V), [])
        other = [f'hoppin-{V}0.tar.gz', f'hoppin-{V}.post1-cp39-abi3-win_amd64.whl', f'hoppin-{V}.zip', 'x.whl']
        self.assertEqual(release_pypi.unexpected(other, V), other)


class Status(unittest.TestCase):
    def rows(self, files):
        def get(url):
            if 'pypi.org' in url:
                return {'urls': [{'filename': name} for name in files]}
            if '/releases/' in url:
                return {'assets': [{'name': f'hoppin-{V}-windows-x64.zip'}]}
            return {}
        return release_status.status(V, get)

    def test_complete_and_missing(self):
        self.assertTrue(all(row[1] for row in self.rows([*WHEELS, SDIST])))
        pypi = self.rows(WHEELS[:4])[-1]
        self.assertFalse(pypi[1])
        self.assertIn('win_amd64', pypi[2])
        self.assertFalse(any(row[1] for row in release_status.status(V, lambda url: None)))

    def test_when_the_issue_changes(self):
        self.assertIsNone(release_status.action(False, 1, False))
        self.assertEqual(release_status.action(False, 3, False), 'open')
        self.assertEqual(release_status.action(False, 0, True), 'update')
        self.assertEqual(release_status.action(True, 9, True), 'close')
        self.assertIsNone(release_status.action(True, 9, False))


def elf(flags):
    """A minimal 64-bit ELF file: one PT_DYNAMIC header and its DT_FLAGS."""
    header = bytearray(64)
    header[:6] = b'\x7fELF\x02\x01'
    struct.pack_into('<Q', header, 32, 64)
    struct.pack_into('<HH', header, 54, 56, 1)
    segment = bytearray(56)
    struct.pack_into('<I', segment, 0, 2)
    struct.pack_into('<Q', segment, 8, 120)
    struct.pack_into('<Q', segment, 32, 32)
    return bytes(header + segment) + struct.pack('<qQqQ', 30, flags, 0, 0)


class StaticTls(unittest.TestCase):
    def wheel(self, flags):
        data = io.BytesIO()
        with zipfile.ZipFile(data, 'w') as archive:
            archive.writestr('hoppin/_hoppin.abi3.so', elf(flags))
        return data

    def test_the_flag(self):
        self.assertEqual(check_wheel_tls.check(self.wheel(0x10)), ['hoppin/_hoppin.abi3.so'])
        self.assertEqual(check_wheel_tls.check(self.wheel(0x8)), [])


if __name__ == '__main__':
    unittest.main()
