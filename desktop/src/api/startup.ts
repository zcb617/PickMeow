import { commands, type UpdateStartupRequest } from './generated/commands'
import { unwrapResponse } from './response'

export type { StartupStateDto, UpdateStartupRequest } from './generated/commands'
export const startupSettings = () => unwrapResponse(commands.startupSettings())
export const updateStartupSettings = (request: UpdateStartupRequest) =>
  unwrapResponse(commands.updateStartupSettings(request))
