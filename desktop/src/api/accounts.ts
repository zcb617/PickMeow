import { commands } from './generated/commands'
import { unwrapResponse } from './response'

export type { FollowDto as Follow, Platform, Profile } from './generated/commands'

export const listFollows = () => unwrapResponse(commands.listFollows())
export const parseProfile = (url: string) => unwrapResponse(commands.parseProfile(url))
export const follow = (
  url: string,
  name: string,
  notes: string,
  youtubeEnabled?: boolean,
  bilibiliEnabled?: boolean,
) =>
  unwrapResponse(commands.follow(url, name, notes, youtubeEnabled ?? null, bilibiliEnabled ?? null))
export type BilibiliProfile = Awaited<ReturnType<typeof previewBilibiliProfile>>
export const previewBilibiliProfile = (url: string) =>
  unwrapResponse(commands.previewBilibiliProfile(url))
export const bilibiliAvatars = () => unwrapResponse(commands.bilibiliAvatars())
export async function refreshBilibiliProfile(id: number) {
  await unwrapResponse(commands.refreshBilibiliProfile(id), 'empty')
}
export const youtubeAvatars = () => unwrapResponse(commands.youtubeAvatars())
export async function refreshYoutubeProfile(id: number) {
  await unwrapResponse(commands.refreshYoutubeProfile(id), 'empty')
}
export async function editFollow(id: number, name: string, notes: string) {
  await unwrapResponse(commands.editFollow(id, name, notes), 'empty')
}
export async function unfollow(id: number) {
  await unwrapResponse(commands.unfollow(id), 'empty')
}
export async function setCollectionEnabled(id: number, enabled: boolean) {
  await unwrapResponse(commands.setCollectionEnabled(id, enabled), 'empty')
}
export async function openProfile(id: number) {
  await unwrapResponse(commands.openProfile(id), 'empty')
}
