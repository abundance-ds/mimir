// Count Unicode characters, as Rust does, not UTF-8 bytes or UTF-16 code units.
export const INCLUDE_CHARS = 72_000
export const chars = text => Array.from(text).length

function excerpt(text, limit) {
  const prefix = Array.from(text).slice(0, Math.max(0, limit)).join('')
  // Prefer a complete paragraph or sentence without discarding most of a long block.
  const floor = prefix.length - Math.min(1000, Math.floor(prefix.length / 5))
  for (const boundary of ['\n\n', '. ', '\n', ' ']) {
    const end = prefix.lastIndexOf(boundary)
    if (end >= floor) return prefix.slice(0, end + (boundary === '. ' ? 1 : 0)).trimEnd()
  }
  return prefix.trimEnd()
}

// Items carry their own truncation notice. Callers reserve space for fixed
// wrappers and separators. Protect short inclusions before dividing the rest.
export function fitInclusions(items, budget = INCLUDE_CHARS) {
  if (!items.length) return []
  const sizes = items.map(item => Math.max(chars(item.content),
    Number.isSafeInteger(item.originalChars) ? item.originalChars : 0))
  const total = sizes.reduce((n, size) => n + size, 0)
  if (total <= budget) return items
  const equal = Math.floor(budget / items.length)
  const short = sizes.reduce((n, size) => size <= equal ? n + size : n, 0)
  let remaining = budget - short
  let weight = total - short
  // Leave space for every notice even if one source is disproportionately large.
  const minimum = Math.min(equal, 256)
  let large = sizes.filter(size => size > equal).length
  return items.map((item, index) => {
    const size = sizes[index]
    if (size <= equal) return item
    large--
    const share = Math.min(remaining - large * minimum, Math.max(minimum, Math.floor(remaining * size / weight)))
    weight -= size
    remaining -= share
    if (item.truncated && chars(item.content) <= share) return item
    const suffix = `\n\n${item.notice}`
    const content = excerpt(item.content, share - chars(suffix))
    return { ...item, content, truncated: true, suffix }
  })
}
