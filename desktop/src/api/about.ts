import { commands } from './generated/commands'
import { unwrapResponse } from './response'

export const aboutInfo = () => unwrapResponse(commands.aboutInfo())
export const openProjectHome = () => unwrapResponse(commands.openProjectHome(), 'empty')
