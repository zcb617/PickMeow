#!/usr/bin/env python3
"""Plan and publish a locked public-main PickMeow Ubuntu DEB release."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import time
import tempfile
import tomllib


MANIFEST = 'desktop/package.json'
PRODUCT = 'social-desktop'
WORKFLOW = '.github/workflows/release.yml'
SHA = re.compile('[0-9a-f]{40}')
PUSH_TITLE = re.compile(rf'Release push ({SHA.pattern}) ({SHA.pattern})')
VERSION = re.compile(r'(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)')


def require(condition, message):
    if not condition:
        raise ValueError(message)


def require_sha(value):
    require(isinstance(value, str) and SHA.fullmatch(value) and value != '0' * 40,
            '缺少有效的公开提交 SHA')


def version_parts(value):
    require(isinstance(value, str) and VERSION.fullmatch(value), '产品版本必须为三段非负整数')
    parts = tuple(map(int, value.split('.')))
    require(all(part < 2**53 for part in parts), '产品版本超出安全整数范围')
    return parts


def git(*args):
    return subprocess.check_output(['git', *args], text=True)


def require_ancestor(old, new):
    require_sha(old)
    require_sha(new)
    # Do not resolve a ref name or fetch a SHA supplied by the dispatcher.
    if subprocess.run(['git', 'merge-base', '--is-ancestor', old, new]).returncode:
        raise ValueError(f'{old} 不是 {new} 的可验证公开历史')


def version_at(sha):
    package = json.loads(git('show', f'{sha}:{MANIFEST}'))
    require(package['name'] == PRODUCT, f'{MANIFEST} 缺少 {PRODUCT}')
    version_parts(package['version'])
    return package['version']


def upgrade(before, sha, trusted_head):
    require_ancestor(sha, trusted_head)
    require_ancestor(before, sha)
    version = version_at(sha)
    initial = bool(re.fullmatch(r'100644 blob [0-9a-f]{40}\tLICENSE\0', git('ls-tree', '-z', before)))
    previous = '0.0.0' if initial else version_at(before)
    require(version_parts(version) >= version_parts(previous), f'禁止版本倒退：{previous} → {version}')
    if previous == version:
        print(f'产品版本仍为 {version}；跳过发布')
        return None
    print(f'公开升版 {previous} → {version}：{before} → {sha}')
    # The LICENSE-only parent has no migration files. Validate the first schema against itself.
    return {'before': before, 'sha': sha, 'version': version,
            'migration_base': sha if initial else before}


def changelog_notes(text, version):
    sections = re.split(r'^##[ \t]+([^\r\n]+)(?:\n|$)', text, flags=re.MULTILINE)
    entries = [body.strip() for heading, body in zip(sections[1::2], sections[2::2])
               if heading.strip() == version]
    require(len(entries) == 1, f'CHANGELOG.md 必须恰有一个 ## {version} 条目')
    content = re.sub(r'<!--.*?-->', '', entries[0], flags=re.DOTALL)
    require(any(line.strip() and not line.lstrip().startswith('#') for line in content.splitlines()),
            f'CHANGELOG.md 的 {version} 条目没有发布内容')
    return entries[0]


def notes_at(sha, version):
    require_sha(sha)
    require(version_at(sha) == version, '锁定提交的版本与发布计划不符')
    return changelog_notes(git('show', f'{sha}:CHANGELOG.md'), version)


class GitHub:
    def __init__(self, repository):
        require(re.fullmatch(r'[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+', repository), '无效的公开仓库名')
        self.repository = repository

    def api(self, endpoint, *, method='GET', data=None, pages=False):
        args = ['gh', 'api', '--method', method, f'repos/{self.repository}/{endpoint}']
        if pages:
            args.extend(['--paginate', '--slurp'])
        if data is not None:
            args.extend(['--input', '-'])
        out = subprocess.check_output(args, input=json.dumps(data) if data is not None else None,
                                      text=True)
        result = json.loads(out) if out else None
        return [entry for page in result for entry in page] if pages else result

    def upload_asset(self, tag, deb):
        subprocess.run(['gh', 'release', 'upload', tag, str(deb), '--repo', self.repository], check=True)


def retry_plan(gh, run_id, trusted_head):
    require(re.fullmatch(r'[1-9][0-9]*', run_id), '请输入原失败 push 工作流的数字 run ID')
    workflow = gh.api('actions/workflows/release.yml')
    run = gh.api(f'actions/runs/{run_id}')
    eligible = (workflow['path'] == WORKFLOW and run['workflow_id'] == workflow['id']
                and run['event'] == 'push' and run['status'] == 'completed'
                and run['conclusion'] == 'failure' and run['head_branch'] == 'main'
                and all((run.get(field) or {}).get('full_name', '').lower() == gh.repository.lower()
                        for field in ('repository', 'head_repository')))
    require(eligible, '仅可重试本仓库 release.yml 在 main 上已失败的 push')
    # GitHub records the original push event bounds in this workflow's run-name.
    bounds = PUSH_TITLE.fullmatch(run['display_title'])
    require(bounds and bounds[2] == run['head_sha'], '失败 run 缺少与公开 SHA 匹配的推送范围')
    plan = upgrade(bounds[1], bounds[2], trusted_head)
    require(plan is not None, '原失败 run 不含有效升版计划')
    require(version_at(trusted_head) == plan['version'],
            '最新 main 的版本与原失败发布不同，不能沿用该失败任务重发')
    # Retry the corrected main snapshot, retaining the failed release's version and baseline.
    # Preflight and publish still reject an existing tag/draft bound to another commit.
    plan['sha'] = trusted_head
    return plan


def push_plan(event, head):
    require(event['ref'] == 'refs/heads/main' and event['after'] == head
            and not any(event[field] for field in ('created', 'deleted', 'forced')),
            '自动发布只接受 GitHub main 的快进推送')
    return upgrade(event['before'], head, head)


def plan_job(gh):
    head = os.environ['GITHUB_SHA']
    require(os.environ['GITHUB_REF'] == 'refs/heads/main' and git('rev-parse', 'HEAD').strip() == head,
            '发布工作流必须从 GitHub main 的事件 SHA 运行')
    event = os.environ['GITHUB_EVENT_NAME']
    if event == 'push':
        plan = push_plan(json.loads(Path(os.environ['GITHUB_EVENT_PATH']).read_text()), head)
    else:
        require(event == 'workflow_dispatch', '不支持的发布事件')
        plan = retry_plan(gh, os.environ['RELEASE_RETRY_RUN'], head)
    with open(os.environ['GITHUB_OUTPUT'], 'a') as out:
        print(f'publish={str(plan is not None).lower()}', file=out)
        for key, value in (plan or {}).items():
            print(f'{key}={value}', file=out)


def tag_commit(gh, obj):
    while obj and obj['type'] == 'tag':
        require_sha(obj['sha'])
        obj = gh.api(f'git/tags/{obj["sha"]}')['object']
    if obj:
        require(obj['type'] == 'commit', '发布标签没有指向提交')
        return obj['sha']
    return None


def release_state(gh, sha, version, notes, *, publishing=False):
    tag = f'v{version}'
    releases = gh.api('releases?per_page=100', pages=True)
    refs = gh.api('git/matching-refs/tags/v')
    tags = {ref['ref'].removeprefix('refs/tags/'): ref['object'] for ref in refs}
    for name in [*tags, *(release['tag_name'] for release in releases)]:
        if name.startswith('v') and VERSION.fullmatch(name[1:]):
            require(version_parts(name[1:]) <= version_parts(version), f'已有更高版本 {name}，禁止倒退发布')
    target = tag_commit(gh, tags.get(tag))
    require(target in (None, sha), f'{tag} 标签指向其他提交：{target}')
    matches = [release for release in releases if release['tag_name'] == tag]
    require(len(matches) <= 1, f'{tag} 存在重复 Release')
    if matches:
        draft = matches[0]
        require(draft['draft'], f'{tag} 已公开发布')
        require(draft['target_commitish'] == sha and draft['body'] == notes and not draft['prerelease'],
                f'{tag} 草稿与锁定提交或更新日志不符')
        return draft, target
    # Read-only tokens may not see drafts. The write job checks again under the release lock.
    require(not publishing or target is None, f'{tag} 已存在但没有可恢复的草稿')
    return None, target


def deb_name(version):
    version_parts(version)
    return f'{PRODUCT}_{version}_amd64.deb'


def single_deb(directory, version, *, tauri_output=False):
    deb = directory / deb_name(version)
    # Tauri keeps its unpacked staging directory next to the finished package.
    files = directory.glob('*.deb') if tauri_output else directory.iterdir()
    require(list(files) == [deb] and deb.is_file() and not deb.is_symlink(),
            f'应当只包含一个 {deb.name}')
    return deb


def deb_digest(deb):
    with deb.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def verify_deb(deb, version):
    for field, expected in {'Package': PRODUCT, 'Version': version, 'Architecture': 'amd64'}.items():
        actual = subprocess.check_output(['dpkg-deb', '-f', str(deb), field], text=True).strip()
        require(actual == expected, f'DEB {field}：期望 {expected}，实际 {actual}')


def inspect_build_log(path):
    workspace = tomllib.loads(Path('Cargo.toml').read_text())['workspace']
    own = {tomllib.loads((Path(member) / 'Cargo.toml').read_text())['package']['name']
           for member in workspace['members']}
    compiled = set(re.findall(r'^\s*Compiling (\S+)', path.read_text(), re.MULTILINE))
    third_party = compiled - own
    print(f'{path.name}：自研编译 {len(compiled & own)} 个，第三方重新编译 {len(third_party)} 个')
    require(not third_party, f'未复用第三方二进制：{", ".join(sorted(third_party))}')


def update_manifest(repository, version, changelog, deb):
    headings = [v.strip() for v in re.findall(r'^##[ \t]+([^\n]+)', changelog, flags=re.MULTILINE)]
    versions = sorted(headings, key=version_parts, reverse=True)
    require(versions and versions[0] == version, '更新日志最新版本与安装包不符')
    releases = [{'version': v, 'notes': changelog_notes(changelog, v)} for v in versions]
    package = {'filename': deb.name, 'size': deb.stat().st_size,
               'url': f'https://github.com/{repository}/releases/download/v{version}/{deb.name}'}
    return {'version': version, 'releases': releases, 'platforms': {'linux-x86_64': package}}


def assets_for(gh, release_id, expected_name):
    assets = gh.api(f'releases/{release_id}/assets?per_page=100', pages=True)
    by_name = {asset['name']: asset for asset in assets}
    require(len(by_name) == len(assets) and by_name.keys() <= {expected_name, 'latest.json'},
            '发布草稿内含意外附件')
    return by_name


def asset_matches(asset, digest, size):
    return (asset['state'] == 'uploaded' and asset['size'] == size
            and asset.get('digest') == f'sha256:{digest}')


def publish(gh, sha, version, notes, deb, digest, changelog):
    require(deb.name == deb_name(version) and deb_digest(deb) == digest, '安装包名称或 SHA-256 不符')
    require(deb.stat().st_size > 0, '安装包为空')
    manifest = update_manifest(gh.repository, version, changelog, deb)
    tag = f'v{version}'
    draft, target = release_state(gh, sha, version, notes, publishing=True)
    if not draft:
        created = gh.api('releases', method='POST', data={'tag_name': tag, 'name': tag,
                         'target_commitish': sha, 'body': notes, 'draft': True, 'prerelease': False})
        # The release list may lag a successful POST. Retry reads only, never the write.
        for delay in (0, 1, 2, 4):
            if delay:
                time.sleep(delay)
            draft, target = release_state(gh, sha, version, notes, publishing=True)
            if draft:
                break
        require(draft and draft['id'] == created['id'], '无法核对刚创建的发布草稿')
    release_id = draft['id']
    assets = assets_for(gh, release_id, deb.name)
    if target is None:
        # GitHub may defer tag creation for drafts. Create one explicitly, never move a tag.
        gh.api('git/refs', method='POST', data={'ref': f'refs/tags/{tag}', 'sha': sha})
    draft, target = release_state(gh, sha, version, notes, publishing=True)
    require(draft and draft['id'] == release_id and target == sha, '无法核对发布草稿及其标签指向')
    with tempfile.TemporaryDirectory() as directory:
        latest = Path(directory) / 'latest.json'
        latest.write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + '\n', encoding='utf-8')
        expected = {deb: digest, latest: deb_digest(latest)}
        for path, checksum in expected.items():
            previous = assets.get(path.name)
            if previous and asset_matches(previous, checksum, path.stat().st_size):
                continue
            if previous:
                gh.api(f'releases/assets/{previous["id"]}', method='DELETE')
            gh.upload_asset(tag, path)
        draft, target = release_state(gh, sha, version, notes, publishing=True)
        require(draft and draft['id'] == release_id and target == sha, '公开前草稿或标签已改变')
        assets = assets_for(gh, release_id, deb.name)
        for path, checksum in expected.items():
            require(path.name in assets and asset_matches(assets[path.name], checksum, path.stat().st_size),
                    f'草稿缺少完整的 {path.name}')
    result = gh.api(f'releases/{release_id}', method='PATCH', data={'draft': False})
    require(result['id'] == release_id and not result['draft'] and result['tag_name'] == tag,
            '无法核对 GitHub Release 公开结果')
    print(f'已发布 {tag}：{sha}')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest='command', required=True)
    sub.add_parser('plan')
    for command in ('preflight', 'publish'):
        sub.add_parser(command)
    package = sub.add_parser('package')
    package.add_argument('directory', type=Path)
    package.add_argument('logs', type=Path, nargs='+')
    args = parser.parse_args()
    if args.command == 'package':
        version = os.environ['RELEASE_VERSION']
        require(git('rev-parse', 'HEAD').strip() == os.environ['RELEASE_SHA'], 'DEB 构建提交未锁定')
        for path in args.logs:
            inspect_build_log(path)
        deb = single_deb(args.directory, version, tauri_output=True)
        verify_deb(deb, version)
        with open(os.environ['GITHUB_OUTPUT'], 'a') as out:
            print(f'path={deb}\ndigest={deb_digest(deb)}', file=out)
        return
    gh = GitHub(os.environ['GITHUB_REPOSITORY'])
    if args.command == 'plan':
        plan_job(gh)
        return
    sha, version = os.environ['RELEASE_SHA'], os.environ['RELEASE_VERSION']
    require_ancestor(sha, git('rev-parse', 'HEAD').strip())
    notes = notes_at(sha, version)
    if args.command == 'preflight':
        release_state(gh, sha, version, notes)
    else:
        deb = single_deb(Path(os.environ['RUNNER_TEMP']) / 'release-deb', version)
        publish(gh, sha, version, notes, deb, os.environ['RELEASE_DIGEST'], git('show', f'{sha}:CHANGELOG.md'))


if __name__ == '__main__':
    try:
        main()
    except (ValueError, OSError, KeyError, subprocess.CalledProcessError) as error:
        raise SystemExit(f'发布检查失败：{error}') from None
