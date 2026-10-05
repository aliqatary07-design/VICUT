/**
 * Mission 25 — proxy workflow (dependency order: first).
 *
 * Asset-level only: proxies are lightweight bin renditions linked from an
 * original asset. No project-document change (no JSON version bump):
 * `MediaAsset.proxy` / `proxyFor` are optional and pass through
 * `toStoredMeta` untouched, so old readers ignore them.
 *
 * Resolution contract (deterministic, documented):
 * - preview/playback decodes the proxy when the link is `ready`, `useProxy`
 *   is true, AND the proxy asset is present in the bin; otherwise original.
 * - export ALWAYS renders the original (`resolveExportAssetId`); the plan
 *   segment carries `proxyAssetId`/`proxyStatus` as provenance only.
 *
 * Pure + zero-dep (no DOM): operates on plain asset objects and id maps.
 */
import { EditorValidationError } from "./types.ts";
import type { MediaAsset, ProxyLink, ProxyStatus } from "./media.ts";

export type { ProxyLink, ProxyStatus };

/** Proxy-of-proxy chains and self-links are rejected loudly. */
export function assertValidProxyLink(
  original: Pick<MediaAsset, "id" | "proxyFor">,
  link: ProxyLink,
): void {
  if (!link || typeof link !== "object" || Array.isArray(link)) {
    throw new EditorValidationError("INVALID_PROXY", "proxy link must be an object", {
      assetId: original.id,
    });
  }
  if (typeof link.proxyAssetId !== "string" || !link.proxyAssetId.trim()) {
    throw new EditorValidationError("INVALID_PROXY", "proxy link needs a proxy asset id", {
      assetId: original.id,
    });
  }
  if (link.proxyAssetId === original.id) {
    throw new EditorValidationError("INVALID_PROXY", "an asset cannot proxy itself", {
      assetId: original.id,
    });
  }
  if (original.proxyFor) {
    throw new EditorValidationError("INVALID_PROXY", "proxy renditions cannot have their own proxy", {
      assetId: original.id,
    });
  }
  if (link.status !== "pending" && link.status !== "ready" && link.status !== "failed") {
    throw new EditorValidationError("INVALID_PROXY", "proxy status must be pending, ready, or failed", {
      assetId: original.id,
    });
  }
  if (typeof link.useProxy !== "boolean") {
    throw new EditorValidationError("INVALID_PROXY", "proxy useProxy must be a boolean", {
      assetId: original.id,
    });
  }
  for (const [field, value] of [["width", link.width], ["height", link.height]] as const) {
    if (value === undefined) continue;
    if (!Number.isInteger(value) || value <= 0) {
      throw new EditorValidationError("INVALID_PROXY", `proxy ${field} must be a positive integer`, {
        assetId: original.id,
      });
    }
  }
}

/** Attach (or replace) a proxy link. Returns a new asset object. */
export function attachProxy(
  original: MediaAsset,
  proxyAsset: Pick<MediaAsset, "id" | "proxyFor" | "width" | "height" | "objectUrl">,
  opts?: { useProxy?: boolean; status?: ProxyStatus },
): MediaAsset {
  if (proxyAsset.id === original.id) {
    throw new EditorValidationError("INVALID_PROXY", "an asset cannot proxy itself", {
      assetId: original.id,
    });
  }
  if (proxyAsset.proxyFor) {
    throw new EditorValidationError("INVALID_PROXY", "a proxy rendition cannot be used as a proxy", {
      assetId: proxyAsset.id,
    });
  }
  const link: ProxyLink = {
    proxyAssetId: proxyAsset.id,
    status: opts?.status ?? "ready",
    useProxy: opts?.useProxy ?? true,
    ...(proxyAsset.width !== undefined ? { width: proxyAsset.width } : {}),
    ...(proxyAsset.height !== undefined ? { height: proxyAsset.height } : {}),
  };
  assertValidProxyLink(original, link);
  return { ...original, proxy: link };
}

/** Remove the proxy link. Returns a new asset object. */
export function detachProxy(original: MediaAsset): MediaAsset {
  if (!original.proxy) return original;
  const next = { ...original };
  delete next.proxy;
  return next;
}

/** Toggle preview preference. Returns a new asset object. */
export function setProxyUse(original: MediaAsset, useProxy: boolean): MediaAsset {
  if (!original.proxy) {
    throw new EditorValidationError("INVALID_PROXY", "asset has no proxy to toggle", {
      assetId: original.id,
    });
  }
  const link: ProxyLink = { ...original.proxy, useProxy };
  assertValidProxyLink(original, link);
  return { ...original, proxy: link };
}

/** Background transcode status update. Returns a new asset object. */
export function setProxyStatus(original: MediaAsset, status: ProxyStatus): MediaAsset {
  if (!original.proxy) {
    throw new EditorValidationError("INVALID_PROXY", "asset has no proxy to update", {
      assetId: original.id,
    });
  }
  const link: ProxyLink = { ...original.proxy, status };
  assertValidProxyLink(original, link);
  return { ...original, proxy: link };
}

export interface PlaybackResolution {
  /** Bin id whose bytes should be decoded for preview/playback. */
  assetId: string;
  /** True when a proxy rendition was selected. */
  isProxy: boolean;
}

/**
 * Resolve which bytes preview/playback should decode. Needs only an id
 * lookup (bin map); never throws — unknown/missing proxies fall back to
 * the original so playback never breaks on a dangling link.
 */
export function resolvePlaybackAsset(
  original: Pick<MediaAsset, "id" | "proxy">,
  hasAsset: (id: string) => boolean,
): PlaybackResolution {
  const link = original.proxy;
  if (link && link.useProxy && link.status === "ready") {
    try {
      if (hasAsset(link.proxyAssetId)) {
        return { assetId: link.proxyAssetId, isProxy: true };
      }
    } catch {
      // Lookup failures fall through to the original below.
    }
  }
  return { assetId: original.id, isProxy: false };
}

/** Export always renders full-resolution originals (proxy = edit-time only). */
export function resolveExportAssetId(original: Pick<MediaAsset, "id">): string {
  return original.id;
}

/** True when the asset carries any proxy link (regardless of status/use). */
export function hasProxy(asset: Pick<MediaAsset, "proxy">): boolean {
  return asset.proxy !== undefined;
}

/** True when preview would currently decode the proxy rendition. */
export function isProxyActive(
  original: Pick<MediaAsset, "id" | "proxy">,
  hasAsset: (id: string) => boolean,
): boolean {
  return resolvePlaybackAsset(original, hasAsset).isProxy;
}
