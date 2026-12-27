#!/usr/bin/env python3
"""Build the real workspace with only the toolchain and the read-only release libraries."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]
RELEASE = Path(tomllib.loads((ROOT / '.cargo/config.toml').read_text())['env']['SOCIAL_BINARY_RELEASE'])


def verify(workspace):
    members = tomllib.loads((ROOT / 'Cargo.toml').read_text())['workspace']['members']
    packages = {tomllib.loads((ROOT / path / 'Cargo.toml').read_text())['package']['name']
                for path in members}
    workspace.mkdir()
    (workspace / 'scripts').mkdir()
    shutil.copyfile(ROOT / 'scripts/check-binary.rs', workspace / 'scripts/check-binary.rs')
    (workspace / 'third-party').mkdir()
    for name in ('Cargo.toml', 'Cargo.lock'):
        shutil.copyfile(ROOT / name, workspace / name)
        shutil.copyfile(ROOT / 'third-party' / name, workspace / 'third-party' / name)
    for path in ['.cargo', 'desktop/resources/linux/web', *members]:
        shutil.copytree(ROOT / path, workspace / path, symlinks=True,
                        ignore=shutil.ignore_patterns('target', 'gen', '.local', '.git'))
    sysroot = subprocess.check_output(['rustc', '--print', 'sysroot'], text=True).strip()
    command = ['bwrap', '--unshare-all', '--die-with-parent', '--new-session', '--clearenv']
    for path in ['/usr', '/bin', '/lib', '/lib64', '/etc']:
        command.extend(['--ro-bind', path, path])
    command += ['--ro-bind', sysroot, '/toolchain', '--ro-bind', str(RELEASE.resolve()), str(RELEASE),
                '--bind', str(workspace), '/app', '--tmpfs', '/tmp', '--proc', '/proc', '--dev', '/dev',
                '--dir', '/home/verify', '--setenv', 'HOME', '/home/verify',
                '--setenv', 'CARGO_HOME', '/tmp/empty', '--setenv', 'CARGO_NET_OFFLINE', 'true',
                '--setenv', 'PATH', '/toolchain/bin:/usr/bin:/bin', '--chdir', '/app', '--', 'cargo']
    seen = set()
    for args in [['check'], ['clippy', '--all-targets', '--', '-D', 'warnings'],
                 ['test'], ['build'], ['build', '--release']]:
        cmd = [*command, args[0], '--workspace', '--locked', '--message-format=json-render-diagnostics',
               *args[1:]]
        output = subprocess.check_output(cmd, text=True)
        compiled = set()
        for line in output.splitlines():
            if not line.startswith('{'):
                print(line)
                continue
            event = json.loads(line)
            if event.get('reason') != 'compiler-artifact' or event['fresh']:
                continue
            package = event['package_id']
            if not package.startswith('path+file:///app/'):
                raise RuntimeError(f'非工作区编译：{package}')
            manifest = workspace / Path(event['manifest_path']).relative_to('/app')
            compiled.add(tomllib.loads(manifest.read_text())['package']['name'])
        seen.update(compiled)
        print(f'cargo {" ".join(args)}：自研 {len(compiled)} 个，第三方重新编译 0 个', flush=True)
    for profile in ['debug', 'release']:
        for binary in ['social-desktop', 'arch-check']:
            if not os.access(workspace / 'target' / profile / binary, os.X_OK):
                raise RuntimeError(f'缺少 {profile}/{binary}')
    if seen != packages:
        raise RuntimeError(f'编译清单异常：{seen}')
    print(f'隔离验证通过：{len(seen)} 个自研工程，第三方重新编译 0 个。')


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='verify-binary-repo-') as tmp:
        verify(Path(tmp) / 'app')
