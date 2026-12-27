import { commands, type SyncSettingsDto } from './generated/commands'
import { unwrapResponse } from './response'

export type { SyncSettingsDto }
export const syncSettings = () => unwrapResponse(commands.syncSettings())
export const updateSyncSettings = (request: SyncSettingsDto) =>
  unwrapResponse(commands.updateSyncSettings(request))
