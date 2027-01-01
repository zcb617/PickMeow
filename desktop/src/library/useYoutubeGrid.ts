import type { Ref } from 'vue'
import type { YoutubeVideo } from '../api/youtube'
import { useVideoGrid } from './useVideoGrid'

export function useYoutubeGrid(
  gallery: Ref<HTMLElement | undefined>,
  videos: Ref<YoutubeVideo[]>,
  active: () => boolean,
) {
  return useVideoGrid(gallery, videos, active, video => video.id)
}
