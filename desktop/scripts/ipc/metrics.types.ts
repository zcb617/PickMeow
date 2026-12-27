// Compile-only regressions. An unused @ts-expect-error means the binding got too permissive.
import { metricHistory, syncMetrics, type MetricHistory } from '../../src/api/library'

const empty: MetricHistory = { rows: [], latest: [null, null, null, null, null] }
const sample: MetricHistory = {
  rows: [{ at: 10, values: ['1.2K', '0', null, '3', '4'] }],
  latest: [
    ['1.2K', 10],
    ['0', 10],
    ['2', 7],
    ['3', 10],
    ['4', 10],
  ],
}
for (const call of [metricHistory, syncMetrics]) {
  const result: Promise<MetricHistory> = call('103')
  // @ts-expect-error the article ID is a string, not a JS integer
  call(103)
  // @ts-expect-error the public entry point takes the ID, not a handwritten payload
  call({ articleId: '103' })
}
// @ts-expect-error latest must have all five slots, including unknowns
empty.latest = [null, null, null, null]
// @ts-expect-error observation values are a fixed tuple, not an unbounded array
sample.rows[0].values = ['1', '2', '3', '4', '5', '6']
// @ts-expect-error latest is required even for an empty history
const missing: MetricHistory = { rows: [] }
// @ts-expect-error a historical value must carry its original time, in milliseconds
sample.latest[2] = ['2', '7']
