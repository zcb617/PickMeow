// Compile-only: consumers must see the response shape, not the looser input shape.
import {
  batchDetails,
  batchScreenshot,
  type Attempt,
  type BatchEvent,
  type BatchRecord,
  type Operation,
} from '../../src/api/batch'

const skipped: Operation['outcome'] = 'skipped'
const progress: BatchEvent = {
  type: 'review',
  progress: { planned: 2, success: 1, skipped: 1, failures: [] },
}
const image: Promise<ArrayBuffer> = batchScreenshot(7, 1, 0)
const old: Pick<NonNullable<Attempt['report']>, 'missing_items'> = { missing_items: null }
// @ts-expect-error the legacy field may be null but must be present in responses
const missing: typeof old = {}
// @ts-expect-error batch IDs are not platform string IDs
batchDetails('7')
// @ts-expect-error typo in the event tag
const wrongEvent: BatchEvent = { type: 'scheduleError', message: 'x' }
// @ts-expect-error operation outcome is a closed enum
const wrongOutcome: Operation['outcome'] = 'done'
// @ts-expect-error a run lifecycle state is not a computed task status
const wrongStatus: BatchRecord['overallStatus'] = 'finished'
// @ts-expect-error skipped is not a run lifecycle state
const wrongState: BatchRecord['state'] = 'skipped'
