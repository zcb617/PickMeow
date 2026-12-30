import { commands, type UpdateWindowSettingsRequest } from './generated/commands'
import { unwrapResponse } from './response'

export type { WindowSettingsDto } from './generated/commands'

export const windowSettings = () => unwrapResponse(commands.windowSettings())
export const updateWindowSettings = (request: UpdateWindowSettingsRequest) =>
  unwrapResponse(commands.updateWindowSettings(request))
