import {
  commands,
  type CookieAction,
  type CollectionSettings_Serialize as CollectionSettings,
  type Settings as BrowserSettings,
} from './generated/commands'
import { unwrapResponse } from './response'

export type {
  Account,
  CookieAction,
  CollectionSettings_Serialize as CollectionSettings,
  Plan_Serialize as SchedulePlan,
  Settings as BrowserSettings,
} from './generated/commands'

export const browserSettings = () => unwrapResponse(commands.browserSettings())
export const collectionSettings = () => unwrapResponse(commands.collectionSettings())
export const selectYoutubeCookies = () =>
  unwrapResponse(commands.selectYoutubeCookies(), 'nullable')
export async function saveCollectionSettings(
  { settings, plan }: CollectionSettings,
  cookieAction?: CookieAction,
) {
  const input = cookieAction ? { ...plan, cookieAction } : plan
  await unwrapResponse(commands.saveCollectionSettings(settings, input), 'empty')
}
export const testBrowser = (settings: BrowserSettings) =>
  unwrapResponse(commands.testBrowser(settings))
export const collectionAccounts = () => unwrapResponse(commands.collectionAccounts())
export async function stopAuthor() {
  await unwrapResponse(commands.stopAuthor(), 'empty')
}
