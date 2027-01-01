import { expect, it } from 'vitest';
import { shellQuote, shellSyntax } from './drop';

it('PowerShell doubles the apostrophe within a quoted path', () => {
  expect(shellQuote("C:/Work/Lee's notes.txt", shellSyntax('windows', 'C:/Tools/pwsh.exe'))).toBe("'C:\\Work\\Lee''s notes.txt'");
});

it('cmd keeps a path containing a space and apostrophe together with double quotes', () => {
  expect(shellQuote("C:/Work/Lee's notes.txt", shellSyntax('windows', 'C:/Windows/System32/cmd.exe'))).toBe('"C:\\Work\\Lee\'s notes.txt"');
});
