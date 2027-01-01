import assert from 'node:assert/strict'
import { checkBuildScripts, checkRust } from './rust.mjs'
import { checkFrontend } from './frontend.mjs'
import { compare, fingerprint } from './guard.mjs'

// Virtual source trees exercise the same parsers, resolver and policy as production.
// No files are injected into the desktop application or its build.
export function selfTest(config) {
  const good = {
    'src-tauri/src/main.rs': `mod linux_single_instance;
      mod commands;
      fn startup() { linux_single_instance::acquire(); social_dao::db::startup(); }
      #[tauri::command] fn list() { social_service::services::account::list(); }`,
    'src-tauri/src/linux_single_instance.rs': `use std::fs;
      pub fn acquire() { let _ = fs::canonicalize("."); }`,
    'src-tauri/src/nested/deep/window_helper.rs': `pub fn focus() { crate::linux_single_instance::acquire(); }`,
    'src-tauri/src/commands/shared.rs': `pub fn unwrap() {}`,
    'src-tauri/src/commands/account.rs': `use social_service::services::account as svc;
      fn run() { super::shared::unwrap(); svc::list(); social_dto::contracts::account::convert(); }`,
    '../social-dto/src/contracts/account.rs': `use social_model::models::account::Account; fn convert() {}`,
    '../social-dto/src/v2/extra/payload.rs': `use social_model::extra::Meta; struct Payload(Meta);`,
    '../social-service/src/lib.rs': `use social_dao::repositories; use social_model::models; pub mod services; pub mod platforms;`,
    '../social-service/src/services/account.rs': `use crate::repositories::account as repo;
      fn list() { repo::list(); crate::services::audit::record(); crate::helpers::deep::util::fmt(); }
      // tauri::Window db.execute("DELETE FROM articles")
      #[cfg(test)] mod tests { use super::*; use rusqlite::Connection; }`,
    '../social-service/src/services/audit.rs': 'fn record() {}',
    '../social-service/src/helpers/deep/util.rs': 'pub fn fmt() {}',
    '../social-service/src/platforms/x.rs':
      'use social_model::models::account::Account; fn read() { self::urls::parse(); } mod urls {}',
    '../social-service/src/platforms/youtube.rs': 'use social_model::models::account::Account;',
    '../social-dao/src/helpers/query_util.rs':
      'pub fn open_db() { let _ = rusqlite::Connection::open_in_memory(); }',
    '../social-dao/src/repositories/account.rs':
      'fn list() { crate::helpers::query_util::open_db(); let _ = rusqlite::Connection::open_in_memory(); }',
    '../social-dao/src/repositories/account/seed.rs':
      'const SEED: &str = include_str!("../../关注名单.md");',
    '../social-dao/src/db/migration.rs':
      'fn prepare(db: rusqlite::Connection) { db.execute_batch("BEGIN;"); }',
    '../social-model/src/models/account.rs': 'pub struct Account { name: String }',
    '../social-model/src/extra.rs': 'pub struct Meta;',
    '../social-common/src/net/retry.rs': 'use social_model::extra::Meta; fn go(_: Meta) {}',
    '../social-api/src/middleware/auth.rs':
      'use social_service::services::account; fn check() { account::list(); }',
  }
  assert.deepEqual(checkRust(good, config), [])
  assert.deepEqual(
    checkRust(
      {
        '../social-service/src/platforms/youtube.rs': 'fn run() { super::ytd::invoke(); }',
        '../social-service/src/platforms/bilibili.rs': 'fn run() { super::ytd::invoke(); }',
        '../social-service/src/platforms/ytd/mod.rs':
          'fn invoke() { std::process::Command::new("ytd"); }',
      },
      config,
    ),
    [],
  )

  const bad = checkRust(
    {
      'src-tauri/src/main.rs': `use tauri::command as endpoint;
#[endpoint] fn bad() { social_dao::db::open(); }`,
      'src-tauri/src/linux_single_instance.rs': `use social_dao::repositories::account;
pub fn acquire() { account::save(); }`,
      'src-tauri/src/commands/account.rs': `use crate::linux_single_instance as single;
#[tauri::command] fn other() {}
fn list() { single::acquire(); }
fn call_cmd() { self::other(); }
fn sql() { use rusqlite::{Connection as Conn}; Conn::open("db"); }`,
      'src-tauri/src/commands/sub/direct.rs': `use social_dao::repositories::account as repo;
fn run() { repo::save(); }`,
      '../social-service/src/services/account.rs': `fn list() { let s = "SELECT * FROM accounts"; }
fn show(app: tauri::AppHandle) {}
fn sync() { super::audit::log() }
#[cfg(test)] mod tests { use super::*; }
fn load() { include_str!("../../关注名单.md"); }`,
      '../social-service/src/services/audit.rs': 'fn log() { super::account::sync(); }',
      '../social-service/src/services/migrate.rs':
        'fn run() { social_dao::db::migration::prepare(); }',
      '../social-service/src/services/sync.rs':
        'fn list() { social_dao::repositories::account::list(); }',
      '../social-service/src/helpers/deep/util.rs': `fn leak_sql() { let s = "DELETE FROM articles"; }
fn leak_tauri(_: tauri::AppHandle) {}`,
      '../social-service/src/platforms/x.rs': `fn save() { social_dao::repositories::account::save(); }
fn read() { super::youtube::read(); }`,
      '../social-service/src/platforms/youtube.rs': 'fn read() {}',
      '../social-service/src/tasks/job.rs':
        'fn run() { social_desktop::commands::account::list(); }',
      '../social-dao/src/repositories/account.rs':
        'fn save() { social_service::services::account::list(); }',
      '../social-dao/src/helpers/query_util.rs':
        'fn back() { social_service::services::account::list(); }',
      '../social-dao/src/db/migration.rs': 'fn prepare() {}',
      '../social-model/src/models/account.rs': 'fn load() { std::fs::read("x"); }',
      '../social-model/src/extra/deep.rs': 'fn load() { std::fs::read("y"); }',
      '../social-common/src/browser.rs': 'use social_dao::db;',
      '../social-dto/src/contracts/batch.rs': `use social_service::services::archive::list;
use tauri::AppHandle;
use std::fs;
use social_dao::repositories::archive::history;
#[tauri::command] fn forbidden() {}`,
      '../social-service/src/services/archive.rs':
        'use social_dto::contracts::batch::BatchHistory;',
      '../social-model/src/models/batch.rs': 'use social_dto::contracts::batch::BatchHistory;',
      '../social-api/src/api/http.rs': `use social_dao::db;
use social_dao::repositories::account;
use tauri::AppHandle;
use social_service::platforms::x;
use std::fs;
fn bad() { let sql = "SELECT * FROM articles"; }`,
      '../social-api/src/middleware/auth.rs': `use std::fs;
fn bad() { let sql = "SELECT * FROM articles"; }`,
    },
    config,
  )
  const expect = (issues, rule, file, line, target) =>
    assert.ok(
      issues.some(
        x =>
          x.rule === rule &&
          x.file.endsWith(`/${file}`) &&
          x.line === line &&
          x.column > 0 &&
          (!target || x.target === target),
      ),
      `未识别 ${rule} ${file}:${line} ${target ?? ''}`,
    )

  expect(bad, 'ARCH-001', 'main.rs', 2, 'social_dao::db::open')
  expect(bad, 'ARCH-012', 'linux_single_instance.rs', 1, 'social_dao::repositories::account')
  expect(
    bad,
    'ARCH-012',
    'commands/account.rs',
    3,
    'social_desktop::linux_single_instance::acquire',
  )
  expect(bad, 'ARCH-012', 'commands/account.rs', 4, 'social_desktop::commands::account::other')
  expect(bad, 'ARCH-001', 'commands/account.rs', 5, 'rusqlite::Connection::open')
  expect(bad, 'ARCH-002', 'commands/sub/direct.rs', 2, 'social_dao::repositories::account::save')
  expect(bad, 'ARCH-003', 'services/account.rs', 1, 'SELECT')
  expect(bad, 'ARCH-004', 'services/account.rs', 2)
  expect(bad, 'ARCH-011', 'services/account.rs', 5)
  expect(
    bad,
    'ARCH-007',
    'services/audit.rs',
    1,
    'service:account → service:audit → service:account',
  )
  expect(bad, 'ARCH-003', 'services/migrate.rs', 1, 'social_dao::db::migration::prepare')
  expect(bad, 'ARCH-012', 'services/sync.rs', 1, 'social_dao::repositories::account::list')
  expect(bad, 'ARCH-003', 'helpers/deep/util.rs', 1, 'DELETE')
  expect(bad, 'ARCH-004', 'helpers/deep/util.rs', 2)
  expect(bad, 'ARCH-009', 'platforms/x.rs', 1)
  expect(bad, 'ARCH-010', 'platforms/x.rs', 2)
  expect(bad, 'ARCH-012', 'tasks/job.rs', 1)
  expect(bad, 'ARCH-005', 'repositories/account.rs', 1)
  expect(bad, 'ARCH-005', 'helpers/query_util.rs', 1)
  expect(bad, 'ARCH-006', 'models/account.rs', 1)
  expect(bad, 'ARCH-006', 'extra/deep.rs', 1)
  expect(bad, 'ARCH-012', 'browser.rs', 1)
  for (const line of [1, 2, 3, 4, 5]) expect(bad, 'ARCH-012', 'contracts/batch.rs', line)
  expect(bad, 'ARCH-012', 'services/archive.rs', 1)
  expect(bad, 'ARCH-006', 'models/batch.rs', 1)
  for (const line of [1, 2, 3, 4, 5, 6]) expect(bad, 'ARCH-012', 'api/http.rs', line)
  for (const line of [1, 2]) expect(bad, 'ARCH-012', 'middleware/auth.rs', line)

  const sharedYtd = checkRust(
    {
      '../social-service/src/platforms/ytd/mod.rs': `fn bad() { super::youtube::run(); }
fn storage() { social_dao::repositories::account::list(); }
fn service() { crate::services::account::list(); }`,
      '../social-service/src/platforms/youtube.rs': 'fn run() { super::bilibili::run(); }',
      '../social-service/src/platforms/bilibili.rs': 'fn run() { super::youtube::run(); }',
    },
    config,
  )
  expect(sharedYtd, 'ARCH-010', 'platforms/ytd/mod.rs', 1)
  expect(sharedYtd, 'ARCH-009', 'platforms/ytd/mod.rs', 2)
  expect(sharedYtd, 'ARCH-012', 'platforms/ytd/mod.rs', 3)
  expect(sharedYtd, 'ARCH-010', 'platforms/youtube.rs', 1)
  expect(sharedYtd, 'ARCH-010', 'platforms/bilibili.rs', 1)

  checkBuildScripts({ 'src-tauri/build.rs': 'fn main() { tauri_build::build() }' })
  assert.throws(
    () => checkBuildScripts({ '../social-dao/build.rs': 'use tauri_build as build;' }),
    /禁止依赖/,
  )
  assert.throws(
    () => checkBuildScripts({ 'src-tauri/build.rs': 'extern crate rusqlite as db;' }),
    /禁止依赖/,
  )
  const binaryEdges = checkRust(
    {
      '../social-api/src/api/http.rs': `use glib as ui;
extern crate chrono as time;
use tauri::Url as ExternalUrl;
fn bad() { let _ = ::r#serde_json::json!({}); infer::get(b"x"); }
#[cfg(test)] mod tests { use reqwest as client; }`,
      '../social-model/src/lib.rs': 'use axum::{Router as HttpRouter};',
    },
    config,
  )
  for (const [offset, path] of ['glib', 'chrono', 'tauri::Url', 'infer::get'].entries()) {
    expect(binaryEdges, 'ARCH-012', 'api/http.rs', offset + 1, `未声明的第三方依赖 ${path}`)
  }
  expect(binaryEdges, 'ARCH-012', 'lib.rs', 1, '未声明的第三方依赖 axum::Router')
  assert.ok(binaryEdges.every(issue => issue.line !== 5 && !issue.target.includes('serde_json')))
  const registry = attr =>
    checkRust(
      {
        'src-tauri/src/main.rs': `macro_rules! ipc_registry { () => {
        fn ipc_handler() { tauri::generate_handler![] }
        ${attr} fn export() { tauri_specta::Builder::new(); }
      } }`,
      },
      config,
    )
  assert.deepEqual(registry('#[cfg(test)]'), [])
  expect(registry(''), 'ARCH-012', 'main.rs', 3, '未声明的第三方依赖 tauri_specta::Builder::new')
  assert.deepEqual(
    checkRust(
      {
        'src-tauri/src/commands/account.rs':
          'fn link() { let u = tauri::Url::parse("x"); u.query(); }',
      },
      config,
    ),
    [],
  )

  const front = checkFrontend({
    'src/api/bridge.ts': `export { invoke as call } from '@tauri-apps/api/core'`,
    'src/Good.vue': `<script setup>import { isTauri } from '@tauri-apps/api/core'</script>`,
    'src/Bad.vue': `<script setup lang="ts">\nimport { invoke as send } from '@tauri-apps/api/core'\n</script>`,
    'src/indirect.ts': `import { call } from './api/bridge'`,
    'src/api/bypass.ts': `import text from '../../../关注名单.md?raw'`,
    'src/namespace.ts': `import * as api from '@tauri-apps/api/core'\napi.invoke('bad')\napi['invoke']('bad')`,
  })
  assert.equal(front.length, 6)
  expect(front, 'ARCH-011', 'api/bypass.ts', 1)
  expect(front, 'ARCH-008', 'Bad.vue', 2)
  expect(front, 'ARCH-008', 'indirect.ts', 1)
  expect(front, 'ARCH-008', 'namespace.ts', 1)
  expect(front, 'ARCH-008', 'namespace.ts', 2)
  expect(front, 'ARCH-008', 'namespace.ts', 3)

  const [one, two, three] = bad
  const base = [fingerprint(one), fingerprint(two)]
  assert.equal(compare([{ ...one, line: 999 }, two], base).existing, 2)
  assert.deepEqual(compare([one, one, two], base).added, [one])
  assert.deepEqual(compare([three], base), { added: [three], stale: base, existing: 0 })
  assert.deepEqual(compare([one], []).added, [one])
  assert.throws(() => checkRust({ 'src-tauri/src/main.rs': 'fn bad(' }, config), /main.rs/)
  assert.throws(
    () => checkRust({ 'src-tauri/src/main.rs': 'use crate::services::*;' }, config),
    /glob import/,
  )
  assert.throws(() => checkFrontend({ 'src/bad.ts': 'let =' }), /bad.ts/)
}
