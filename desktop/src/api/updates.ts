import { commands, type UpdateAction, type UpdateSettings } from './generated/commands'
import { unwrapResponse } from './response'

export type { UpdateAction, UpdateSettings } from './generated/commands'
export const updateStatus = () => unwrapResponse(commands.updateStatus())
export const configureUpdates = (settings: UpdateSettings) =>
  unwrapResponse(commands.configureUpdates(settings), 'empty')
export const runUpdate = (action: UpdateAction) =>
  unwrapResponse(commands.runUpdate(action), 'empty')
