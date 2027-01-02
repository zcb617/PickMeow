import { commands } from './generated/commands'
import { unwrapResponse } from './response'

export type { YtdStatus_Serialize as YtdStatus } from './generated/commands'
export const ytdStatus = () => unwrapResponse(commands.ytdStatus())
export const checkYtdUpdate = () => unwrapResponse(commands.checkYtdUpdate())
export const updateYtd = () => unwrapResponse(commands.updateYtd())
