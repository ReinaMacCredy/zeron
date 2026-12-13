import { afterEach, expect, it, vi } from "vitest";
import { handleAuthRoute } from "../../src/auth-routes";
import type { Env } from "../../src/env";

vi.mock("cloudflare:workers", () => ({ DurableObject: class {}, WorkflowEntrypoint: class {} }));

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it.each([
  [0, 503],
  [429, 429],
  [500, 503],
  [400, 401]
])("maps refresh provider status %i to %i", async (status, expected) => {
  vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.stubGlobal("fetch", async () => {
    if (!status) throw new TypeError("offline");
    return Response.json({ error: "invalid_grant" }, { status });
  });
  const url = new URL("https://example.test/auth/refresh");
  const request = new Request(url, { method: "POST", body: JSON.stringify({ refreshToken: "test" }) });
  const response = await handleAuthRoute(request, { WORKOS_API_KEY: "test" } as Env, url);
  expect(response?.status).toBe(expected);
  if (expected === 401) expect(await response?.json()).toMatchObject({ code: "invalid_grant" });
});
