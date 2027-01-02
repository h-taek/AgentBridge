# Quickstart

Open a session, switch agents, save a memory, and start a subagent.

## 1. Open a session

1. Launch Ergane and press [[⌘]][[N]], [[Ctrl]][[N]].
2. Choose a folder. Leave it as **No folder** if you only want to ask a question.
3. Choose a harness. Optionally, choose a model and reasoning effort.
4. Describe the task and press [[Enter]].

A session tab opens and runs the CLI you chose. From here it works just as it does in your terminal.

## 2. Continue with another agent

Open a new session in the same project with a different harness, then ask:

```
Pick up where Claude left off.
```

The agent reads the project summary and recent conversation, then continues. You do not need to paste anything.

## 3. Save a memory

```
Always check with me before you commit. Remember that.
```

The agent saves this to memory. From the next session on, the other agents read it too. Open **Memory** in the left panel to see what is saved.

## 4. Start a subagent

```
Have Codex review the current changes.
```

The agent starts a Codex session as a subagent, reads its report when it finishes, and tells you the result.

## 5. Ask how to use Ergane

```
How do I connect to another computer over SSH in Ergane?
```

The agent looks up these docs and answers.

## Next steps

- [Sessions](https://ergane.work/docs/en/sessions.md): open, resume, and delete sessions
- [Working context](https://ergane.work/docs/en/context.md): when conversations are summarized and which model writes the summary
- [Orchestration](https://ergane.work/docs/en/orchestration.md): split one plan across several agents
