export type FutureApiErrorPayload = {
  error?: unknown;
  message?: unknown;
  detail?: unknown;
  code?: unknown;
  action?: unknown;
  request_id?: unknown;
};

export class FutureClientError extends Error {
  readonly code?: string;
  readonly action?: string;
  readonly requestId?: string;
  readonly status?: number;

  constructor(message: string, details: { code?: string; action?: string; requestId?: string; status?: number } = {}) {
    super(message);
    this.name = "FutureClientError";
    this.code = details.code;
    this.action = details.action;
    this.requestId = details.requestId;
    this.status = details.status;
  }
}

function nonEmptyString(value: unknown): string | undefined {
  return typeof value === "string" && value.trim() ? value.trim() : undefined;
}

export async function apiErrorFromResponse(
  response: Response,
  fallback = "The request could not be completed."
): Promise<FutureClientError> {
  let body: FutureApiErrorPayload = {};
  try {
    const parsed: unknown = await response.json();
    if (parsed && typeof parsed === "object") body = parsed as FutureApiErrorPayload;
  } catch {
    // Gateways can return empty or non-JSON error responses.
  }

  const message =
    nonEmptyString(body.message) ??
    nonEmptyString(body.error) ??
    nonEmptyString(body.detail) ??
    nonEmptyString(response.statusText) ??
    fallback;
  const action = nonEmptyString(body.action);
  const requestId =
    nonEmptyString(response.headers.get("x-request-id")) ??
    nonEmptyString(body.request_id);
  const code = nonEmptyString(body.code);
  const diagnostic = [
    action && !message.includes(action) ? action : "",
    requestId ? `Reference: ${requestId}` : "",
    !requestId && response.status ? `HTTP ${response.status}` : ""
  ].filter(Boolean).join(" · ");

  return new FutureClientError(diagnostic ? `${message} (${diagnostic})` : message, {
    code,
    action,
    requestId,
    status: response.status
  });
}

export function normalizeClientError(cause: unknown, fallback: string): FutureClientError {
  if (cause instanceof FutureClientError) return cause;
  if (cause instanceof Error) {
    if (cause.name === "TypeError") {
      return new FutureClientError(`${fallback} Check the network connection and API URL.`);
    }
    return new FutureClientError(cause.message.trim() || fallback);
  }
  return new FutureClientError(fallback);
}

/** Log actionable diagnostics without recording request bodies, tokens, or personal data. */
export function reportClientError(operation: string, cause: unknown): void {
  const error = normalizeClientError(cause, "An unexpected client error occurred.");
  console.error("[Future] Client operation failed", {
    operation,
    message: error.message,
    code: error.code,
    status: error.status,
    requestId: error.requestId
  });
}
