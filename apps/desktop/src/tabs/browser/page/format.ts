export type ConsoleRecord = {
  kind: 'console';
  t: string | number;
  level: string;
  source: string;
  text: string;
};

export type NetworkRecord = {
  kind: 'net';
  t: string | number;
  url: string;
  type: string;
  method?: string;
  status?: number;
  size?: number;
};

export function formatConsole(records: ConsoleRecord[], options: { pattern?: string; errors?: boolean; limit?: number } = {}): string {
  const pattern = options.pattern === undefined ? undefined : new RegExp(options.pattern);
  if (options.limit !== undefined && options.limit <= 0) return '기록이 없다.';
  return records.filter((record) => (!options.errors || record.level === 'error') && (!pattern || pattern.test(record.text)))
    .slice(-(options.limit ?? 100))
    .map((record) => `[${new Date(record.t).toISOString()}] [${record.level}] (${record.source}) ${record.text}`).join('\n') || '기록이 없다.';
}

export function formatNetwork(records: NetworkRecord[], options: { url?: string; limit?: number } = {}): string {
  if (options.limit !== undefined && options.limit <= 0) return '기록이 없다.';
  return records.filter((record) => options.url === undefined || record.url.includes(options.url))
    .slice(-(options.limit ?? 100))
    .map((record) => `[${new Date(record.t).toISOString()}] ${record.url} ${record.type}${record.method === undefined ? '' : ` ${record.method}`}${record.status === undefined ? '' : ` ${record.status}`}${record.size === undefined ? '' : ` ${record.size}`}`).join('\n') || '기록이 없다.';
}
