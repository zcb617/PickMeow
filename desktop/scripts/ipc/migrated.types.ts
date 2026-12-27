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
  type Article,
  type ArticleVersion,
  type Report,
  type ResyncResult,
  type Row,
  type SearchHit,
} from '../../src/api/library'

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
    post: { enabled: true, interval: 2, unit: 'hours' },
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
// @ts-expect-error the link request has no caller-supplied content type
collectContent({ mode: 'link', url: 'https://x.com/sample/status/77', content: ['post'] }, () => {})
