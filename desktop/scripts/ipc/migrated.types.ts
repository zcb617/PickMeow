// Compile-only: check the public wrappers, including previously handwritten contracts.
import { editFollow, type Follow } from '../../src/api/accounts'
import { collectBatch, repairBatchMedia } from '../../src/api/batch'
import { collectContent } from '../../src/api/collection'
import {
  saveCollectionSettings,
  type BrowserSettings,
  type SchedulePlan,
} from '../../src/api/browser'
import {
  articleVersions,
  getArticleVersion,
  getCover,
  getMedia,
  getVersionCover,
  getVersionMedia,
  importArchive,
  resyncArticle,
  setShortPostFavorite,
  type Article,
  type ArticleVersion,
  type Report,
  type ResyncResult,
  type Row,
  type SearchHit,
  type ShortPost,
} from '../../src/api/library'
import {
  getYoutubeCover,
  listYoutubeVideos,
  setYoutubeFavorite,
  youtubeChannelId,
  youtubeDetails,
  youtubeFavoriteCount,
  type YoutubeVideo,
  type YoutubeVideoDetail,
} from '../../src/api/youtube'

const edit: Promise<void> = editFollow(7, '示例', '')
const profile: Pick<Follow, 'platform' | 'handle' | 'url'> = {
  platform: 'x',
  handle: 'sample',
  url: 'https://x.com/sample',
}
const settings: BrowserSettings = {
  active: 'local',
  localUrl: 'http://127.0.0.1:9222',
  dockerUrl: '',
}
const save: Promise<void> = saveCollectionSettings({
  settings,
  plan: {
    enabled: false,
    times: [],
    scope: ['Articles', 'post'],
    post: { enabled: true, interval: 2, unit: 'hours', collector: 'xbrowser', batchSize: 12 },
    youtube: { enabled: false, times: [], poToken: false, useGpu: false },
    bilibili: { enabled: false, times: [], useGpu: false },
  },
})
const batch: Promise<void> = collectBatch(false)
const cover: Promise<ArrayBuffer> = getCover('7')
const media: Promise<ArrayBuffer> = getMedia('7', 0)
const versions: Promise<ArticleVersion[]> = articleVersions('7')
const versionDetail: Promise<Article> = getArticleVersion('7', 1)
const versionCover: Promise<ArrayBuffer> = getVersionCover('7', 1)
const versionMedia: Promise<ArrayBuffer> = getVersionMedia('7', 1, 0)
const resynced: Promise<ResyncResult> = resyncArticle('7')
const unknownTimeVersion: ArticleVersion = {
  versionId: 1,
  collectedMs: null,
  isLatest: true,
  state: 'full',
  missing: 0,
  managed: false,
}
const report: Promise<Report | null> = importArchive(p => {
  const total: number = p.total
})
const root: Awaited<typeof report> = {
  root: '归档目录',
  issues: [],
  total: 1,
  added: 1,
  skipped: 0,
  updated: 0,
  failed: 0,
}
const span: SearchHit['title'][number] = [1, 3]
const nullable: Pick<Row, 'views'> = { views: null }
const safeMetric: Row['views'] = 42
const largeMetric: Row['views'] = '9007199254740993'
const ranked: SearchHit['rank'] = 1
const unranked: SearchHit['rank'] = '18446744073709551615'

// @ts-expect-error follow IDs are numbers
editFollow('7', '', '')
// @ts-expect-error request and response settings keep camel-case keys
const snake: BrowserSettings = { active: 'local', local_url: '', dockerUrl: '' }
// @ts-expect-error collection kinds are case-sensitive
const wrongKind: SchedulePlan['scope'] = ['Post']
// @ts-expect-error interval unit must be minutes or hours
const wrongUnit: SchedulePlan['post']['unit'] = 'days'
// @ts-expect-error collector values must match the lowercase Rust contract
const wrongCollector: SchedulePlan['post']['collector'] = 'XBrowser'
// @ts-expect-error the optional retry source is not a string
collectBatch(true, '7')
// @ts-expect-error wrong type of callback for nested repair progress
repairBatchMedia(7, (event: { phase: string }) => {})
// @ts-expect-error the report contains the selected root
const noRoot: Report = { issues: [], total: 1, added: 1, skipped: 0, updated: 0, failed: 0 }
// @ts-expect-error article-media positions are numeric
getMedia('7', '0')
// @ts-expect-error internal paths are not public fields
const internal: keyof Article = 'relative'
// @ts-expect-error spans have exactly two Unicode positions
const longSpan: SearchHit['title'][number] = [1, 3, 4]
// @ts-expect-error the nullable response field cannot be omitted
const noViews: Pick<Row, 'views'> = {}
// @ts-expect-error search rank is required and never null
const noRank: SearchHit['rank'] = null
// @ts-expect-error the response uses the original snake-case key
const wrongKey: keyof AuthorReport = 'missingItems'
// @ts-expect-error version IDs are numeric
getArticleVersion('7', '1')
// @ts-expect-error article IDs are strings
resyncArticle(7)
// @ts-expect-error collectedMs may be null but must be present in responses
const missingCollected: ArticleVersion = {
  versionId: 1,
  isLatest: true,
  state: 'full',
  missing: 0,
  managed: true,
}

collectContent(
  { mode: 'authors', platform: 'x', content: ['Articles', 'post'], author: null },
  event => {
    if (event.type === 'author') {
      const phase: 'scan' | 'collect' = event.progress.phase
    }
  },
)
// @ts-expect-error the manual author picker only supports X
collectContent({ mode: 'authors', platform: 'youtube', content: ['post'] }, () => {})
collectContent({ mode: 'youtubeChannels', accountIds: [7], days: 1 }, () => {})
collectContent({ mode: 'youtubeRetry', taskId: 7 }, () => {})
const videos: Promise<YoutubeVideo[]> = listYoutubeVideos({
  sort: 'comments',
  fromDate: '2026-05-01',
  toDate: '2026-05-02',
})
import {
  listBilibiliVideos,
  getBilibiliVideo,
  getBilibiliCover,
  bilibiliDetails,
  bilibiliRunState,
  bilibiliChannelId,
  controlBilibiliRun,
  openBilibiliSource,
  type BilibiliVideo,
  type BilibiliVideoDetail,
  type BilibiliRunState,
} from '../../src/api/bilibili'
import { previewBilibiliProfile, type BilibiliProfile } from '../../src/api/accounts'
const biliVideos: Promise<BilibiliVideo[]> = listBilibiliVideos({
  sort: 'comments',
  favoritesOnly: true,
})
const biliDetail: Promise<BilibiliVideoDetail> = getBilibiliVideo('BV0000000001')
const biliCover: Promise<ArrayBuffer> = getBilibiliCover('BV0000000001')
const biliState: Promise<BilibiliRunState | null> = bilibiliRunState()
const biliChannel: Promise<string | null> = bilibiliChannelId(7)
const biliPreview: Promise<BilibiliProfile> = previewBilibiliProfile(
  'https://space.bilibili.com/123',
)
controlBilibiliRun(7, 'continue')
openBilibiliSource('BV0000000001', 2)
collectContent({ mode: 'bilibiliChannels', accountIds: [7], days: 1 }, () => {})
collectContent({ mode: 'bilibiliRetry', taskId: 7 }, () => {})
collectContent({ mode: 'bilibiliPart', bvid: 'BV0000000001', part: 2 }, () => {})
// @ts-expect-error Bilibili task IDs are numbers
bilibiliDetails('7')
// @ts-expect-error only pause/continue/stop actions are accepted
controlBilibiliRun(7, 'resume')
// @ts-expect-error BV IDs are strings
getBilibiliVideo(7)
// @ts-expect-error Bilibili filters use dates, not timestamps
listBilibiliVideos({ fromMs: 1 })
// @ts-expect-error transcript belongs to a part, never a card
const biliTranscript: keyof BilibiliVideo = 'transcript'
// @ts-expect-error YouTube IDs must not leak into Bilibili card contracts
const biliYoutubeId: keyof BilibiliVideo = 'id'
// @ts-expect-error part number is numeric
openBilibiliSource('BV0000000001', '2')
const dateOnly: YoutubeVideo['publishedDate'] = '2026-05-02'
// @ts-expect-error publication time is not an epoch timestamp
const timestamp: keyof YoutubeVideo = 'publishedMs'
// @ts-expect-error video filters use dates, not milliseconds
listYoutubeVideos({ fromMs: 0 })
const youtubeCover: Promise<ArrayBuffer> = getYoutubeCover('Example_V01')
const boundChannel: Promise<string | null> = youtubeChannelId(7)
const saveShortPost: Promise<void> = setShortPostFavorite('7', true)
const saveYoutube: Promise<void> = setYoutubeFavorite('Example_V01', false)
const savedVideos: Promise<YoutubeVideo[]> = listYoutubeVideos({ favoritesOnly: true })
const favoritesTotal: Promise<number> = youtubeFavoriteCount()
const shortPostFavorite: ShortPost['favorite'] = false
const youtubeVideoFavorite: YoutubeVideo['favorite'] = true
const detailFavorite: YoutubeVideoDetail['summary']['favorite'] = false
// @ts-expect-error omitted favoritesOnly is allowed, but null is not a boolean
listYoutubeVideos({ favoritesOnly: null })
// @ts-expect-error post identifiers are native strings
setShortPostFavorite(7, true)
// @ts-expect-error the public card list does not include the transcript
const transcriptKey: keyof YoutubeVideo = 'transcript'
// @ts-expect-error task identifiers are not strings
youtubeDetails('7')
// @ts-expect-error days must be numeric
collectContent({ mode: 'youtubeChannels', accountIds: null, days: '1' }, () => {})
// @ts-expect-error YouTube collection uses natural days, not minutes
collectContent({ mode: 'youtubeChannels', accountIds: null, minutes: 60 }, () => {})
// @ts-expect-error the link request has no caller-supplied content type
collectContent({ mode: 'link', url: 'https://x.com/sample/status/77', content: ['post'] }, () => {})
