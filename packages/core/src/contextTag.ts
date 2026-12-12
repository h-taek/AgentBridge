// Single source of truth for the AgentBridge injected-context delimiters.
//
// The injected block is wrapped in a plain `<agentbridge-context>` … `</agentbridge-context>`
// pair. The codex transcript reader classifies the block as non-user input by matching the
// name prefix (CONTEXT_TAG_NAME_PREFIX) with startsWith — it never parses the closing tag and
// is agnostic to any tag attributes, so the delimiters stay attribute-free. (The former
// `k="…"` sentinel existed only for the PTY display filter, which has been removed.)
//
// The hooks no longer inject this block (0.11.0 spec/02 §4); the reader still recognizes it in
// transcripts recorded before that change.

export const CONTEXT_OPEN_TAG = '<agentbridge-context>';

// Sentinel-agnostic name prefix. Matches the OPEN tag regardless of attributes AND legacy
// `<agentbridge-context k="…">` tags baked into transcripts recorded before this change, so
// the reader keeps recognizing pre-change sessions (backward compatibility).
export const CONTEXT_TAG_NAME_PREFIX = '<agentbridge-context';
