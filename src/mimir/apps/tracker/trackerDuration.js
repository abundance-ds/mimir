export function duration(seconds) {
  const value = Math.max(0, Number(seconds || 0))
  if (value < 60) return `${Math.ceil(value)}s`
  const minutes = Math.round(value / 60)
  if (minutes < 60) return `${minutes}m`
  return minutes % 60 ? `${Math.floor(minutes / 60)}h ${minutes % 60}m` : `${minutes / 60}h`
}
