#!/usr/bin/env python3
"""Publish the locked Linux release libraries. Business Cargo never runs this script."""
import argparse
from contextlib import contextmanager
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]
PROJECT = ROOT / 'third-party'
CONFIG = ROOT / '.cargo/config.toml'
REPO = Path('/var/lib/pickmeow/.binary-repo')
TARGET = REPO / '.native-target'


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def release_dir():
    # Pin each checkout to its dependency specification, not a machine or build mode.
    key = digest(PROJECT / 'Cargo.toml') + digest(PROJECT / 'Cargo.lock')
    return REPO / hashlib.sha256(key.encode()).hexdigest()[:20]


RELEASE = release_dir()


def inputs(config):
    return {'rustc': subprocess.check_output(['rustc', '-vV'], text=True),
            'manifest': digest(PROJECT / 'Cargo.toml'), 'lock': digest(PROJECT / 'Cargo.lock'),
            'config': hashlib.sha256(config.encode()).hexdigest()}


def validate(directory, spec):
    index = json.loads((directory / 'index.json').read_bytes())
    if index['inputs'] != spec or not index['files']:
        raise ValueError('公共库与依赖、配置或编译器不匹配')
    if checksums(directory) != index['files']:
        raise ValueError('公共库文件缺失或损坏')


def checksums(directory):
    return {str(p.relative_to(directory)): digest(p) for p in directory.rglob('*')
            if p.is_file() and p != directory / 'index.json'}


# Cargo compares output mtimes and may write its outputs. Never share writable
# cache inodes with consumers. Only restore private copies for a real update.
CACHE = TARGET / 'release'
RECORD = TARGET / 'published.json'
LIBRARY = re.compile(r'lib\w+\.rlib|deps/lib\w+-[0-9a-f]+\.(?:rlib|so)', re.ASCII)


def published():
    # Derive paths from the local publication indexes, never from the cache record.
    for generation in REPO.glob('native-*'):
        index = generation / 'index.json'
        if generation.is_symlink() or index.is_symlink() or (generation / 'deps').is_symlink():
            continue
        try:
            files = json.loads(index.read_bytes())['files']
        except (OSError, KeyError, ValueError, TypeError):
            continue  # A damaged index is not a recovery source.
        if isinstance(files, dict):
            for name, checksum in files.items():
                if LIBRARY.fullmatch(name) and isinstance(checksum, str):
                    yield name, checksum, generation / name


def cache_record():
    for path in (TARGET, CACHE, CACHE / 'deps', RECORD):
        if path.is_symlink():
            raise ValueError(f'增量缓存不允许符号链接：{path}')
    if not RECORD.exists():
        return {}
    entries = json.loads(RECORD.read_bytes())
    if not isinstance(entries, dict) or not all(
        LIBRARY.fullmatch(name) and isinstance(item, list) and len(item) == 2
        and isinstance(item[0], str) and re.fullmatch('[0-9a-f]{64}', item[0])
        and type(item[1]) is int and 0 < item[1] < 2**63 for name, item in entries.items()
    ):
        raise ValueError(f'增量缓存恢复记录无效：{RECORD}')
    return entries


def compact_cache():
    entries = cache_record()
    remove = set()
    for name, checksum, source in published():
        path = CACHE / name
        if path in remove or not path.is_file() or path.is_symlink():
            continue
        if (source.is_file() and not source.is_symlink() and digest(source) == checksum
                and digest(path) == checksum):
            entries[name] = [checksum, path.stat().st_mtime_ns]
            remove.add(path)
    if remove:
        # An interrupted deletion is idempotent: the next check collects leftovers.
        with tempfile.NamedTemporaryFile(dir=TARGET, mode='w', delete=False) as tmp:
            json.dump(entries, tmp, sort_keys=True)
        Path(tmp.name).replace(RECORD)
        for path in remove:
            path.unlink()
        print(f'增量缓存去重 {len(remove)} 个文件名')


def restore_cache():
    entries = cache_record()
    if not entries:
        return
    copies = {}
    with tempfile.TemporaryDirectory(dir=TARGET) as tmp:
        for name, checksum, source in published():
            entry = entries.get(name)
            path = CACHE / name
            if not entry or entry[0] != checksum:
                continue
            if path.is_symlink():
                raise ValueError(f'增量缓存不允许符号链接：{path}')
            if path.exists():
                continue
            if not source.is_file() or source.is_symlink():
                continue
            path.parent.mkdir(parents=True, exist_ok=True)
            key = checksum, entry[1]
            if key in copies:
                os.link(copies[key], path)  # Only between private cache aliases.
                continue
            copy = Path(tmp) / 'library'
            shutil.copyfile(source, copy)
            if digest(copy) != checksum:
                continue  # Missing or corrupt: let Cargo rebuild this artifact.
            os.utime(copy, ns=(entry[1], entry[1]))
            copy.replace(path)
            copies[key] = path
    RECORD.unlink()  # Do not restore obsolete outputs after Cargo starts writing.


@contextmanager
def private_cache():
    try:
        restore_cache()
        yield
    finally:
        compact_cache()


def metadata(stage, event, prefix):
    # Preserve Cargo links metadata without runtime references to registry sources or OUT_DIR.
    out = Path(event['out_dir'])
    dest = stage / 'metadata'
    for line in (out.parent / 'output').read_text().splitlines():
        key, _, value = line.removeprefix('cargo:').partition('=')
        name = prefix + key.upper()
        if name.endswith('_PERMISSION_FILES_PATH'):
            paths = []
            for i, item in enumerate(json.loads(Path(value).read_bytes())):
                src = out / item
                path = dest / name / f'{i}{src.suffix}'
                path.parent.mkdir(exist_ok=True)
                shutil.copyfile(src, path)
                paths.append(str(RELEASE / path.relative_to(stage)))
            (dest / f'{name}.json').write_text(json.dumps(paths))
        elif name.endswith('_GLOBAL_API_SCRIPT_PATH'):
            shutil.copyfile(value, dest / f'{name}.js')


def publish_library(lib, dest, generations):
    # Only link equal, verified release files. The mutable Cargo cache must never
    # share writable inodes with published worktree dependencies.
    checksum = digest(lib)
    for generation in generations:
        prior = generation / lib.relative_to(TARGET / 'release')
        if prior.is_file() and not prior.is_symlink() and digest(prior) == checksum:
            os.link(prior, dest)
            return
    shutil.copyfile(lib, dest)
    dest.chmod(0o444)


def build(stage):
    # Let Cargo select the exact hashed artifacts. A glob would include stale versions
    # after an incremental update. -p exposes stable names for the direct dependencies.
    lock = tomllib.loads((PROJECT / 'Cargo.lock').read_text())
    root = next(p for p in lock['package'] if p['name'] == 'third-party')
    cmd = ['cargo', 'build', '--manifest-path', str(PROJECT / 'Cargo.toml'), '--locked',
           '--release', '--target-dir', str(TARGET), '--message-format=json-render-diagnostics',
           '-p', 'third-party']
    for dep in root['dependencies']:
        cmd.extend(['-p', dep.replace(' ', '@')])
    # Cargo searches for config from cwd, not --manifest-path. Do not inherit app's
    # --extern or DEP_TAURI_* while initializing (including from staged snapshots).
    env = {k: v for k, v in os.environ.items() if k not in {
        'RUSTFLAGS', 'CARGO_BUILD_BUILD_DIR', 'RUSTC_WRAPPER', 'RUSTC_WORKSPACE_WRAPPER'}}
    env['CARGO_ENCODED_RUSTFLAGS'] = ''
    events = subprocess.check_output(cmd, cwd=ROOT.parent, env=env)
    (stage / 'deps').mkdir()
    (stage / 'metadata').mkdir()
    generations = [p for p in REPO.glob('native-*') if p.is_dir() and not p.is_symlink()]
    compiled = set()
    for line in events.splitlines():
        event = json.loads(line)
        package = event.get('package_id', '')
        if not package.startswith('registry+'):
            continue
        if event['reason'] == 'build-script-executed':
            if '#tauri@' in package:
                metadata(stage, event, 'DEP_TAURI_')
            elif '#tauri-plugin-dialog@' in package:
                metadata(stage, event, 'DEP_TAURI_PLUGIN_DIALOG_')
        elif event['reason'] == 'compiler-artifact':
            if not event['fresh']:
                compiled.add(package)
            for filename in event['filenames']:
                lib = Path(filename)
                if lib.suffix not in ('.rlib', '.so'):
                    continue
                dest = stage / lib.relative_to(TARGET / 'release')
                publish_library(lib, dest, generations)
                if dest.parent == stage:
                    hashed = next(Path(p).with_suffix('.rlib') for p in event['filenames']
                                  if p.endswith('.rmeta'))
                    os.link(dest, stage / 'deps' / hashed.name)
    print(f'第三方重新编译 {len(compiled)} 个（按 Cargo package ID 去重）')


def check_config(stage, text):
    config = tomllib.loads(text)
    flags = [f'-Ldependency={RELEASE}/deps']
    for lib in sorted(stage.glob('lib*.rlib')):
        flags.extend(['--extern', f'{lib.stem[3:]}={RELEASE / lib.name}'])
    for key in ('rustflags', 'rustdocflags'):
        if config['build'][key].split() != flags:
            raise ValueError(f'{CONFIG} 的 {key} 与直接依赖不匹配')
    expected = {p.stem: str(RELEASE / 'metadata' / p.name)
                for p in (stage / 'metadata').iterdir() if p.is_file()}
    expected['SOCIAL_BINARY_RELEASE'] = str(RELEASE)
    expected['DEP_TAURI_DEV'] = 'false'
    if config['env'] != expected:
        raise ValueError(f'{CONFIG} 与 Tauri 权限或脚本不匹配')


def replace_config(original, text):
    if text == original:
        return
    tmp = tempfile.NamedTemporaryFile(dir=CONFIG.parent, delete=False)
    pending = Path(tmp.name)
    try:
        with tmp:
            tmp.write(text.encode())
            tmp.flush()
            os.fchmod(tmp.fileno(), stat.S_IMODE(CONFIG.stat().st_mode))
            os.fsync(tmp.fileno())
        if CONFIG.read_bytes() != original.encode():
            raise ValueError('更新期间 Cargo 配置已改变，未覆盖')
        pending.replace(CONFIG)
    finally:
        pending.unlink(missing_ok=True)


def initialize(update_config):
    REPO.mkdir(parents=True, exist_ok=True)
    with (REPO / 'init.lock').open('a') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        original = text = CONFIG.read_bytes().decode()
        configured = tomllib.loads(text)['env']['SOCIAL_BINARY_RELEASE']
        if configured != str(RELEASE):
            if not update_config:
                raise SystemExit('依赖规格已变化，请执行 npm run rust:deps -- --update-config 并提交配置')
            if Path(configured).parent != REPO:
                raise ValueError('公共库路径不正确，未修改配置')
            text = text.replace(configured, str(RELEASE))
        spec = inputs(text)
        if RELEASE != release_dir():
            raise ValueError('等待期间依赖已改变，请重新初始化')
        if RELEASE.exists():
            try:
                validate(RELEASE, spec)
            except (OSError, KeyError, TypeError, ValueError) as error:
                print(f'更新公共库：{error}', flush=True)
            else:
                replace_config(original, text)
                compact_cache()
                print('公共库校验通过，第三方重新编译 0 个')
                return
        # Only switch the public link after a successful, validated build. Keep the
        # previous generation intact for readers and never mutate legacy repositories.
        with private_cache(), tempfile.TemporaryDirectory(dir=REPO) as tmp:
            stage = Path(tmp) / 'release'
            stage.mkdir()
            build(stage)
            check_config(stage, text)
            for name in ('Cargo.toml', 'Cargo.lock'):
                shutil.copyfile(PROJECT / name, stage / name)
            (stage / 'generation').write_text(hashlib.sha256(json.dumps(spec).encode()).hexdigest())
            index = {'inputs': spec, 'files': checksums(stage)}
            (stage / 'index.json').write_text(json.dumps(index, sort_keys=True, indent=2))
            validate(stage, inputs(text))
            if CONFIG.read_bytes() != original.encode():
                raise ValueError('构建期间 Cargo 配置已改变，未发布')
            generation = REPO / f'native-{Path(tmp).name}'
            stage.rename(generation)
            stage.symlink_to(generation.name, target_is_directory=True)
            stage.replace(RELEASE)
            replace_config(original, text)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('action', choices=['init', 'path'])
    parser.add_argument('--update-config', action='store_true', help='显式同步受控配置中的依赖摘要')
    args = parser.parse_args()
    print(RELEASE, flush=True)
    if args.action == 'init':
        initialize(args.update_config)
