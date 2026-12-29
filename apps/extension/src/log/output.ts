import * as vscode from 'vscode';

let channel: vscode.OutputChannel | undefined;

export function getOutputChannel(): vscode.OutputChannel {
  if (!channel) {
    channel = vscode.window.createOutputChannel('Ergane');
  }
  return channel;
}

export function log(msg: string): void {
  getOutputChannel().appendLine(`[Ergane] ${msg}`);
}

export function warn(msg: string): void {
  getOutputChannel().appendLine(`[Ergane WARN] ${msg}`);
}

export function error(msg: string): void {
  getOutputChannel().appendLine(`[Ergane ERROR] ${msg}`);
}
