const TG_RESERVED_PATHS = new Set([
  "joinchat",
  "addstickers",
  "addtheme",
  "addemoji",
  "addlist",
  "share",
  "proxy",
  "socks",
  "iv",
  "setlanguage",
  "bg",
  "login",
  "giftcode",
  "invoice",
  "nft",
  "boost",
]);

const TG_MESSAGE_LINK_RE =
  /^https?:\/\/(?:t\.me|telegram\.me|telegram\.dog)\/(?:c\/\d+(?:\/\d+)?\/\d+(?:-\d+)?|(?:s\/)?[A-Za-z][A-Za-z0-9_]{3,}(?:\/\d+)?\/\d+(?:-\d+)?)(?:[?#].*)?$/i;

const TG_PLAINTEXT_RE =
  /https?:\/\/(?:t\.me|telegram\.me|telegram\.dog)\/(?:c\/\d+(?:\/\d+)?\/\d+(?:-\d+)?|(?:s\/)?[A-Za-z][A-Za-z0-9_]{3,}(?:\/\d+)?\/\d+(?:-\d+)?)/gi;

/** 判断并规范化 Telegram 公开/私有/话题消息链接，不合法则返回 null */
export function normalizeTelegramMessageUrl(raw: string): string | null {
  const trimmed = raw.trim();
  if (!TG_MESSAGE_LINK_RE.test(trimmed)) return null;

  try {
    const parsed = new URL(trimmed);
    const segments = parsed.pathname.split("/").filter(Boolean);
    if (segments.length < 2) return null;

    const first = segments[0].toLowerCase();
    if (TG_RESERVED_PATHS.has(first)) return null;

    return `https://t.me/${segments.join("/")}`;
  } catch {
    return null;
  }
}

/** 从纯文本节点中提取全部合法的 Telegram 消息链接 */
export function extractTelegramLinks(text: string): string[] {
  const results: string[] = [];
  const matches = text.matchAll(TG_PLAINTEXT_RE);
  for (const m of matches) {
    const norm = normalizeTelegramMessageUrl(m[0]);
    if (norm) results.push(norm);
  }
  return results;
}

/** 生成简洁的可读标签，例如 t.me/c/123456/789 或 @channel #123 */
export function formatTelegramLinkLabel(canonicalUrl: string): string {
  try {
    const parsed = new URL(canonicalUrl);
    const segments = parsed.pathname.split("/").filter(Boolean);
    if (segments[0] === "c" && segments.length >= 3) {
      return `私有频道 ${segments[1]} #${segments[segments.length - 1]}`;
    }
    if (segments[0] === "s" && segments.length >= 3) {
      return `@${segments[1]} #${segments[segments.length - 1]}`;
    }
    if (segments.length >= 2) {
      return `@${segments[0]} #${segments[segments.length - 1]}`;
    }
  } catch {
    // ignore
  }
  return canonicalUrl.replace(/^https?:\/\//i, "");
}
