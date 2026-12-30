import { inject, provide, shallowRef, type InjectionKey } from 'vue'
import type { YoutubeVideo } from '../api/youtube'

export const youtubePlayerOrigin = 'https://www.youtube.com'
type Video = Pick<YoutubeVideo, 'id' | 'title' | 'channelId'>

export type YoutubePlaybackSession = Video & {
  src: string
  seek?: { seconds: number }
}
export type YoutubePlaybackAnchor = { id: string; area: HTMLElement; viewport: HTMLElement }

const playbackKey: InjectionKey<ReturnType<typeof provideYoutubePlayback>> =
  Symbol('youtubePlayback')

export function provideYoutubePlayback() {
  const session = shallowRef<YoutubePlaybackSession>()
  const anchor = shallowRef<YoutubePlaybackAnchor>()

  function play(video: Video, startMs: number) {
    const seconds = Math.floor(startMs / 1000)
    const current = session.value
    if (current?.id === video.id) {
      // 逐字稿跳转不要重建 iframe，否则会丢失用户在播放器内选择的设置。
      session.value = { ...current, seek: { seconds } }
      return
    }
    const url = new URL('/embed/' + encodeURIComponent(video.id), youtubePlayerOrigin)
    url.searchParams.set('autoplay', '1')
    url.searchParams.set('start', String(seconds))
    url.searchParams.set('enablejsapi', '1')
    url.searchParams.set(
      'origin',
      location.protocol === 'tauri:' ? 'https://local.socialworkspace.desktop' : location.origin,
    )
    session.value = { id: video.id, title: video.title, channelId: video.channelId, src: url.href }
  }
  function stop() {
    session.value = undefined
  }

  const playback = { session, anchor, play, stop }
  provide(playbackKey, playback)
  return playback
}

export function useYoutubePlayback() {
  const playback = inject(playbackKey)
  if (!playback) throw new Error('YouTube 播放器未挂载')
  return playback
}
