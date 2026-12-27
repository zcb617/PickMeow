import { Channel } from '@tauri-apps/api/core'
import { commands, type CollectRequest_Deserialize } from './generated/commands'
import { unwrapResponse } from './response'

export type {
  CollectionKind,
  AuthorProgressDto as AuthorProgress,
  AuthorReportDto_Serialize as AuthorReport,
} from './generated/commands'
export type CollectRequest = CollectRequest_Deserialize

type Progress = Parameters<Parameters<typeof commands.collectContent>[1]['onmessage']>[0]
export function collectContent(request: CollectRequest, update: (event: Progress) => void) {
  const progress = new Channel<Progress>()
  progress.onmessage = update
  return unwrapResponse(commands.collectContent(request, progress))
}
