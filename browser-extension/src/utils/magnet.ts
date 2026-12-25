/**
 * InfoHash 标准化与四层磁力/种子正则工具
 * - 支持 v1 40 位 Hex、v1 32 位 Base32 及 v2 btmh:1220 + 64 位 Hex
 * - 裸 Hash 识别结合上下文关键词过滤，避免误撞 Git SHA-1
 */

export const FULL_MAGNET_REGEX =
  /magnet:\?xt=urn:(?:btih:[a-zA-Z0-9]{32,40}|btmh:1220[a-fA-F0-9]{64})(?:&[a-zA-Z0-9_.\-%+~=:\/]*)*/gi;

export const BARE_HEX40_REGEX = /\b[a-fA-F0-9]{40}\b/g;
export const BARE_BASE32_REGEX = /\b[A-Z2-7]{32}\b/g;

const MAGNET_CONTEXT_KEYWORDS =
  /(磁力|种子|磁链|神秘代码|特征码|hash|infohash|magnet|torrent|bt下载|ed2k|下载链接)/i;

const BASE32_ALPHABET = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/** 将 32 位 RFC4648 Base32 解码为 40 位小写十六进制 Hex */
export function base32ToHex(b32: string): string | null {
  const clean = b32.trim().toUpperCase();
  if (clean.length !== 32) return null;

  let bits = 0;
  let value = 0;
  const bytes: number[] = [];

  for (let i = 0; i < clean.length; i++) {
    const idx = BASE32_ALPHABET.indexOf(clean[i]);
    if (idx === -1) return null;
    value = (value << 5) | idx;
    bits += 5;
    if (bits >= 8) {
      bytes.push((value >>> (bits - 8)) & 0xff);
      bits -= 8;
    }
  }

  if (bytes.length !== 20) return null;
  return bytes.map((b) => b.toString(16).padStart(2, "0")).join("");
}

/** 标准化输入为唯一小写 InfoHash（用于全页与客户端去重） */
export function normalizeInfoHash(input: string): string | null {
  const s = input.trim();

  if (s.toLowerCase().startsWith("magnet:?")) {
    const mV2 = s.match(/xt=urn:btmh:1220([a-fA-F0-9]{64})/i);
    if (mV2) return `btmh:1220${mV2[1].toLowerCase()}`;

    const mV1 = s.match(/xt=urn:btih:([a-zA-Z0-9]{32,40})/i);
    if (mV1) return normalizeBareHash(mV1[1]);
    return null;
  }

  return normalizeBareHash(s);
}

export function normalizeBareHash(raw: string): string | null {
  const s = raw.trim();
  const v2 = s.match(/^(?:urn:)?btmh:1220([a-fA-F0-9]{64})$/i);
  if (v2) return `btmh:1220${v2[1].toLowerCase()}`;

  const stripped = s.replace(/^urn:btih:/i, "");
  if (/^[a-fA-F0-9]{40}$/.test(stripped)) {
    return stripped.toLowerCase();
  }
  if (/^[A-Z2-7]{32}$/i.test(stripped)) {
    return base32ToHex(stripped);
  }
  return null;
}

/** 将标准化 InfoHash 补全为标准 magnet URI */
export function toMagnetUri(normalizedHash: string, displayName?: string): string {
  const base = normalizedHash.startsWith("btmh:1220")
    ? `magnet:?xt=urn:${normalizedHash}`
    : `magnet:?xt=urn:btih:${normalizedHash}`;
  return displayName ? `${base}&dn=${encodeURIComponent(displayName)}` : base;
}

/** 提取磁力链接中的 dn 显示名 */
export function extractMagnetDisplayName(magnetUrl: string): string | null {
  try {
    const u = new URL(magnetUrl);
    const dn = u.searchParams.get("dn");
    return dn && dn.trim() ? dn.trim() : null;
  } catch {
    return null;
  }
}

/** 从纯文本提取完整 magnet 链接列表 */
export function extractFullMagnets(text: string): string[] {
  const matches = text.match(FULL_MAGNET_REGEX);
  return matches ? Array.from(new Set(matches)) : [];
}

/**
 * 智能提取上下文相关的裸 InfoHash：
 * 仅当文本窗口内包含磁力/种子/hash/BT 等关键词时才识别，避免误报 Git commit SHA-1
 */
export function extractContextualBareHashes(text: string): string[] {
  if (!MAGNET_CONTEXT_KEYWORDS.test(text)) {
    return [];
  }

  const found = new Set<string>();
  const hexMatches = text.match(BARE_HEX40_REGEX) || [];
  for (const h of hexMatches) {
    const norm = normalizeBareHash(h);
    if (norm) found.add(norm);
  }

  const b32Matches = text.match(BARE_BASE32_REGEX) || [];
  for (const b of b32Matches) {
    const norm = normalizeBareHash(b);
    if (norm) found.add(norm);
  }

  return Array.from(found);
}
