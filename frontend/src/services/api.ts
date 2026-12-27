import axios, { AxiosError } from 'axios'
import type { CreateRoomResponse, ErrorBody, JoinRoomResponse, RoomStatusResponse } from '@/types'
import { config } from '@/config'
import { saveSession } from './sessions'

/** An HTTP error with the server's error code, if it sent one. */
export class ApiError extends Error {
  readonly status: number | null
  readonly code: string

  constructor(status: number | null, body: Partial<ErrorBody> | undefined, fallback: string) {
    super(body?.message || fallback)
    this.status = status
    this.code = body?.code || (status === null ? 'network_error' : 'http_error')
  }
}

const client = axios.create({
  baseURL: config.apiUrl,
  headers: { 'Content-Type': 'application/json' },
  timeout: 10000,
})

async function call<T>(fn: () => Promise<{ data: T }>, fallback: string): Promise<T> {
  try {
    return (await fn()).data
  } catch (error) {
    const e = error as AxiosError<ErrorBody>
    throw new ApiError(e.response?.status ?? null, e.response?.data, fallback)
  }
}

export const apiClient = {
  createRoom(): Promise<CreateRoomResponse> {
    return call(() => client.post<CreateRoomResponse>('/api/rooms'), 'Failed to create room')
  },

  getRoomStatus(roomId: string): Promise<RoomStatusResponse> {
    return call(
      () => client.get<RoomStatusResponse>(`/api/rooms/${encodeURIComponent(roomId)}`),
      'Failed to check room',
    )
  },

  /** Join a room and remember the credentials for it. */
  async joinRoom(roomId: string, name?: string): Promise<JoinRoomResponse> {
    const response = await call(
      () => client.post<JoinRoomResponse>(`/api/rooms/${encodeURIComponent(roomId)}/join`, { name: name || undefined }),
      'Failed to join room',
    )
    saveSession(response.roomId, { playerId: response.playerId, token: response.token })
    return response
  },
}
