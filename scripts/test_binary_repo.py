"""Cache tests use only disposable files, never the machine's shared repository."""
import importlib.util
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch


class CacheTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        spec = importlib.util.spec_from_file_location('repo', Path(__file__).with_name('binary-repo.py'))
        self.repo = m = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(m)
        m.REPO = self.root
        m.TARGET = self.root / '.native-target'
        m.RECORD = m.TARGET / 'published.json'
        m.CACHE = m.TARGET / 'release'
        self.generation = self.root / 'native-test'
        self.names = ['libexample.rlib', 'deps/libexample-abc123.rlib']
        for folder in (m.CACHE, self.generation):
            (folder / 'deps').mkdir(parents=True)
            (folder / self.names[0]).write_bytes(b'library')
            os.link(folder / self.names[0], folder / self.names[1])
        self.private = m.CACHE / self.names[0]
        self.public = self.generation / self.names[0]
        self.public.chmod(0o444)
        (self.generation / 'index.json').write_text(json.dumps({'files': m.checksums(self.generation)}))

    def test_config_update_is_atomic_and_preserves_permissions(self):
        m = self.repo
        m.CONFIG = self.root / 'config.toml'
        m.CONFIG.write_bytes(b'old\r\n')
        m.CONFIG.chmod(0o640)
        before = m.CONFIG.stat()
        files = set(self.root.iterdir())
        for target, method in [(os, 'fsync'), (Path, 'replace')]:
            with self.subTest(method=method), patch.object(target, method, side_effect=OSError):
                with self.assertRaises(OSError):
                    m.replace_config('old\r\n', 'new\r\n')
                self.assertEqual(m.CONFIG.read_bytes(), b'old\r\n')
                self.assertEqual(m.CONFIG.stat().st_ino, before.st_ino)
                self.assertEqual(set(self.root.iterdir()), files)
        m.replace_config('old\r\n', 'new\r\n')
        self.assertEqual(m.CONFIG.read_bytes(), b'new\r\n')
        self.assertEqual(m.CONFIG.stat().st_mode, before.st_mode)
        self.assertNotEqual(m.CONFIG.stat().st_ino, before.st_ino)
        self.assertEqual(set(self.root.iterdir()), files)

    def test_config_update_keeps_concurrent_edit(self):
        m = self.repo
        m.CONFIG = self.root / 'config.toml'
        m.CONFIG.write_text('old')
        files = set(self.root.iterdir())
        with patch.object(os, 'fsync', side_effect=lambda _: m.CONFIG.write_text('other edit')):
            with self.assertRaisesRegex(ValueError, '未覆盖'):
                m.replace_config('old', 'new')
        self.assertEqual(m.CONFIG.read_text(), 'other edit')
        self.assertEqual(set(self.root.iterdir()), files)

    def test_private_update_preserves_time_and_recovers_on_failure(self):
        m = self.repo
        original = self.public.stat()
        timestamp = self.private.stat().st_mtime_ns - 12345
        os.utime(self.private, ns=(timestamp, timestamp))
        unrelated = m.CACHE / 'libother.rlib'
        unrelated.write_bytes(b'unrelated')
        m.compact_cache()
        self.assertFalse(self.private.exists())
        with self.assertRaisesRegex(RuntimeError, 'interrupted'):
            with m.private_cache():
                self.assertEqual(self.private.stat().st_mtime_ns, timestamp)
                self.assertTrue(self.private.samefile(m.CACHE / self.names[1]))
                self.assertFalse(self.private.samefile(self.public))
                raise RuntimeError('interrupted')
        self.assertFalse(self.private.exists())
        self.assertEqual(unrelated.read_bytes(), b'unrelated')
        self.assertEqual(self.public.stat().st_mtime_ns, original.st_mtime_ns)
        self.assertEqual(self.public.stat().st_ino, original.st_ino)

    def test_interrupted_compaction_can_resume(self):
        m = self.repo
        with patch.object(Path, 'unlink', side_effect=InterruptedError):
            with self.assertRaises(InterruptedError):
                m.compact_cache()
        self.assertEqual(set(m.cache_record()), set(self.names))
        m.compact_cache()
        m.restore_cache()
        self.assertEqual(self.private.read_bytes(), b'library')

    def test_bad_public_bytes_never_seed_cargo(self):
        m = self.repo
        m.compact_cache()
        self.public.chmod(0o644)
        self.public.write_bytes(b'corrupt')
        m.restore_cache()
        self.assertFalse(any((m.CACHE / name).exists() for name in self.names))

    def test_path_escape_and_redirected_cache_fail_closed(self):
        m = self.repo
        m.compact_cache()
        entries = m.cache_record()
        for key in ['../../libescape.rlib', '/tmp/libexample.rlib', 'deps/../libexample.rlib']:
            m.RECORD.write_text(json.dumps({key: entries[self.names[0]]}))
            with self.assertRaises(ValueError):
                m.restore_cache()
        m.RECORD.write_text(json.dumps(entries))
        (m.CACHE / 'deps').rmdir()
        (m.CACHE / 'deps').symlink_to(self.root)
        with self.assertRaises(ValueError):
            m.restore_cache()
        self.assertFalse(self.private.exists())


if __name__ == '__main__':
    unittest.main()
