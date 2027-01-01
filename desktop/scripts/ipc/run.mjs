import { spawnSync } from 'node:child_process'
import {
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  renameSync,
  rmSync,
  writeFileSync,
} from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { sources } from '../architecture/guard.mjs'
import { checkBindings, checkCurrent, checkRegistry, output, scanBindings } from './contract.mjs'
import { checkResponseBindings } from './response.mjs'

function exportBindings(dir, check) {
  const args = [
    'scripts/rust-tools.mjs',
    'cargo',
    'test',
    '--locked',
    '--manifest-path',
    '../Cargo.toml',
    '--workspace',
    '--',
    check ? 'ipc_' : 'ipc_export',
    '--format=pretty',
    '--color=never',
  ]
  const run = spawnSync(process.execPath, args, {
    env: { ...process.env, DESKTOP_IPC_EXPORT_DIR: dir },
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'inherit'],
  })
  if (run.error) throw run.error
  process.stdout.write(run.stdout)
  if (run.status !== 0) throw Error('Rust IPC 导出或契约测试失败')
  const required = [
    'ipc_export',
    'ipc_export_rejects_bare_returns_and_noncanonical_rejections',
    'ipc_export_verifies_response_wire_values',
  ]
  if (check) {
    required.push(
      'ipc_metrics_round_trip',
      'ipc_history_preserves_positions_null_and_each_observation_time',
      'ipc_rejects_unsafe_millis_in_either_location',
      'ipc_discovery_and_overall_status_preserve_distinct_denominators',
      'ipc_task_history_details_and_screenshots',
      'ipc_watch_batch_replays_then_delivers_live_messages',
      'ipc_batch_events_retain_wire_shape_and_reject_invalid_progress',
      'ipc_operation_rejects_unrecognized_labels',
      'ipc_follow_commands_flatten_profile_and_check_ids',
      'ipc_follow_youtube_switch_is_independent_of_x_collection',
      'ipc_collection_settings_keep_payload_keys_and_validation',
      'ipc_youtube_cookie_selection',
      'ipc_bilibili_cards_directory_and_transcript_preserve_distinct_granularity',
      'ipc_bilibili_cover_is_raw_and_favorites_metrics_are_bv_scoped',
      'ipc_bilibili_history_details_run_state_and_controls_keep_task_identity',
      'ipc_bilibili_profiles_and_external_links_reject_wrong_platform_without_side_effects',
      ...(process.platform === 'win32'
        ? []
        : ['ipc_bilibili_preview_refresh_and_metric_sync_use_real_command_bindings']),
      'ipc_youtube_library_keeps_search_metadata_detail_and_cover_distinct',
      'ipc_youtube_follow_opens_previously_archived_videos_without_binding_channel',
      'ipc_youtube_favorite_count_is_independent_of_search_and_pagination',
      'ipc_youtube_collection_request_rejects_invalid_inputs_without_tasks',
      'ipc_youtube_existing_link_returns_a_task_reference_without_remote_work',
      'ipc_youtube_control_binds_task_id_and_rejects_non_channel_or_inactive_runs',
      'ipc_update_settings_and_actions',
      'ipc_sync_settings_require_positive_integers_and_save_both_values',
      'ipc_archive_video_grants_scoped_ranges_and_rejects_unavailable_media',
      'ipc_library_json_and_raw_images_preserve_wire_contract',
      'ipc_short_post_library_projects_distinct_posts_and_bounds_media_selection',
      'ipc_import_requires_channel_and_preserves_report_root_and_null',
      'ipc_library_preserves_large_metrics_and_blank_search_rank',
      'ipc_collect_content_author_sends_progress_and_honors_stop',
      'ipc_collect_batch_binds_optional_source_and_closed_control',
      'ipc_collect_content_link_and_repair_channels_keep_results_and_order',
      'ipc_collect_content_separates_mixed_results_and_ignores_invalid_schedule',
      'ipc_progress_rejects_invalid_labels_and_unsafe_counts',
      'ipc_response_keeps_false_success_and_business_rejection_on_distinct_channels',
    )
  }
  const passed = new Set(
    run.stdout.split(/\r?\n/).flatMap(line => {
      const test = /^test (\S+) \.\.\. ok$/.exec(line)
      return test ? [test[1].split('::').at(-1)] : []
    }),
  )
  for (const name of required) {
    if (!passed.has(name)) throw Error(`必需测试未通过或未执行：${name}`)
  }
  const registry = JSON.parse(readFileSync(join(dir, 'registry.json'), 'utf8'))
  const bindings = readFileSync(join(dir, 'commands.ts'), 'utf8')
  if (!bindings.trim()) throw Error('自动生成的前端调用文件为空')
  return { registry, bindings }
}

function main(dir, mode) {
  if (!['check', 'generate'].includes(mode)) throw Error('需要明确指定 check 或 generate')
  const check = mode === 'check'
  const { registry, bindings } = exportBindings(dir, check)
  const definitions = checkRegistry(sources('src-tauri/src', /\.rs$/), registry)
  const generated = {
    'commands.ts': bindings,
    'registry.json': JSON.stringify(registry, null, 2) + '\n',
  }
  const frontend = sources('src', /\.(?:vue|[cm]?[jt]sx?)$/)
  checkResponseBindings(frontend, bindings, registry.raw)
  for (const path of ['src', 'src/api', output]) {
    const stat = lstatSync(path, { throwIfNoEntry: false })
    if (stat && !stat.isDirectory()) throw Error(`IPC 输出目录不是普通目录：${path}`)
  }
  if (check) {
    const errors = []
    for (const [name, expected] of Object.entries(generated)) {
      const path = `${output}/${name}`
      const actual = lstatSync(path, { throwIfNoEntry: false })?.isFile()
        ? readFileSync(path, 'utf8')
        : undefined
      try {
        checkCurrent(path, actual, expected)
      } catch (error) {
        errors.push(error.message)
      }
    }
    try {
      console.log(checkBindings(frontend, registry, definitions))
    } catch (error) {
      errors.push(error.message)
    }
    if (errors.length) throw Error(errors.join('\n'))
  } else {
    scanBindings(
      { ...frontend, [`${output}/commands.ts`]: bindings },
      registry.typed,
      registry.legacy,
    )
    mkdirSync(output, { recursive: true })
    const staging = mkdtempSync(`${output}/.ipc-`)
    try {
      for (const [name, content] of Object.entries(generated)) {
        writeFileSync(join(staging, name), content)
        renameSync(join(staging, name), join(output, name))
      }
    } finally {
      rmSync(staging, { recursive: true, force: true })
    }
    console.log(`已生成 ${output}/commands.ts 和 registry.json`)
    const { typed, legacy } = registry
    console.log(
      `IPC 已注册 ${typed.length + legacy.length}；生成绑定 ${typed.length}：${typed.join(', ')}`,
    )
    if (legacy.length)
      console.log(
        `未配置自动生成的接口有 ${legacy.length} 个（检查不会通过）：${legacy.join(', ')}`,
      )
  }
}

function runNode(args) {
  const run = spawnSync(process.execPath, args, { stdio: 'inherit' })
  if (run.error) throw run.error
  if (run.status !== 0) throw Error(`未通过（${run.signal ?? run.status}）`)
}

// A migration gap must block acceptance, not prevent independent regressions from running.
function checkAll(dir) {
  const failures = []
  function check(label, task) {
    try {
      task()
    } catch (error) {
      failures.push(`${label}：${error.message}`)
    }
  }
  check('接口注册和前端调用', () => main(dir, 'check'))
  check('IPC 自测', () => runNode(['scripts/ipc/check-node.mjs']))
  if (failures.length) throw Error(failures.join('\n'))
  console.log('前后端接口检查通过')
}

const dir = mkdtempSync(join(tmpdir(), 'desktop-ipc-'))
const mode = process.argv[2]
try {
  if (mode === 'check') checkAll(dir)
  else main(dir, mode)
} catch (error) {
  console.error(mode === 'check' ? '前后端接口检查未通过：' : 'IPC 生成未完成：', error.message)
  process.exitCode = 1
} finally {
  rmSync(dir, { recursive: true, force: true })
}
