// Existing YouTube callers keep their public names; pure display helpers are shared.
export {
  videoChannelAvatar as youtubeChannelAvatar,
  videoMetricLabels as youtubeMetricLabels,
  formatVideoObservation as formatYoutubeObservation,
  formatVideoDuration as formatYoutubeDuration,
  formatVideoCount as formatYoutubeCount,
  videoTranscriptLines as youtubeTranscriptLines,
  videoSegmentTiming as youtubeSegmentTiming,
  videoSearchSpans as youtubeSearchSpans,
} from './videoView.ts'
