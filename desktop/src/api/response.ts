import type { ApiResponse_Serialize } from './generated/commands'

export class CommandResponseError extends Error {
  readonly code: number
  readonly extendData: ApiResponse_Serialize<null>['extendData']

  constructor({ code, message, extendData }: ApiResponse_Serialize<unknown>) {
    super(message)
    this.code = code
    this.extendData = extendData
  }

  override toString() {
    return this.message
  }
}

function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function isResponse(value: unknown): value is ApiResponse_Serialize<unknown> {
  return (
    isObject(value) &&
    ['code', 'message', 'data', 'extendData'].every(key => Object.hasOwn(value, key)) &&
    typeof value.code === 'number' &&
    Number.isSafeInteger(value.code) &&
    typeof value.message === 'string' &&
    (value.extendData === null || isObject(value.extendData))
  )
}

function responseError(response: ApiResponse_Serialize<unknown>) {
  if (response.code === 200 || response.data !== null) return new TypeError('IPC 失败响应格式错误')
  return new CommandResponseError(response)
}

type ResponseDataMode<T> = [T] extends [null] ? ['empty'] : null extends T ? ['nullable'] : []

export async function unwrapResponse<T>(
  request: Promise<ApiResponse_Serialize<T>>,
  ...[mode]: ResponseDataMode<NoInfer<T>>
): Promise<T> {
  let response: ApiResponse_Serialize<T>
  try {
    response = await request
  } catch (error) {
    // Tauri can reject before the Command runs (for example, when an argument is missing).
    throw isResponse(error) ? responseError(error) : error
  }
  if (!isResponse(response)) throw new TypeError('IPC 响应格式错误')
  if (response.code !== 200) throw responseError(response)
  const { data } = response
  if (
    data === undefined ||
    (mode === 'empty' ? data !== null : data === null && mode !== 'nullable')
  ) {
    throw new TypeError('IPC 成功响应的 data 不符合契约')
  }
  return data
}
