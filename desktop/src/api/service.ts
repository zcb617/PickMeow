import { commands, type HarnessKind, type SaveApiServiceRequest } from './generated/commands'
import { unwrapResponse } from './response'
export type {
  HarnessKind,
  HarnessStatus,
  HarnessItemDto,
  HarnessOverviewDto,
  ApiServiceStatus,
  ApiServiceStateDto,
  SaveApiServiceRequest,
} from './generated/commands'
export const apiServiceState = () => unwrapResponse(commands.apiServiceState())
export const saveApiService = (request: SaveApiServiceRequest) =>
  unwrapResponse(commands.saveApiServiceSettings(request))
export const harnessStatus = () => unwrapResponse(commands.harnessStatus())
export const syncHarness = (kind: HarnessKind) => unwrapResponse(commands.syncHarness(kind))
export const syncAllHarnesses = () => unwrapResponse(commands.syncAllHarnesses())
export const removeHarness = (kind: HarnessKind) => unwrapResponse(commands.removeHarness(kind))
