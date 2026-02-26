---
name: digest-jira
description: Fetch Jira tickets, then digest them and define the change scope
model: haiku
---

Fetch Jira tickets and produce structured summaries with clearly defined change scopes.

## Steps

1. **Fetch tickets.** Run the Jira CLI to fetch tickets:

```bash
jira issue list --raw -q '$1'
```

2. **Filter existing tickets.** Check `{{CWD}}/tmp/` for existing `*_ticket.md` files. Skip any issue that already has a matching `{issue_no}_ticket.md` file. Collect the remaining new tickets into a list.

3. **Read architecture.** Read `{{CWD}}/arch.md` to understand the project's module structure. If `arch.md` does not exist, note that change scope and solution sections should be omitted.

4. **Distribute tickets to subagents.** Divide the new tickets evenly across subagents:
   - If 5 or more tickets: spawn 5 subagents.
   - If fewer than 5 tickets: spawn 2 subagents (or 1 if only 1 ticket).

   Each subagent receives its assigned tickets' raw content plus the `arch.md` content (if available). Each subagent extracts for every ticket:
   - **Problem:** What is the issue?
   - **Expected behavior:** What should happen?
   - **Actual behavior:** What currently goes wrong?
   - **Comments:** Condensed into a single coherent paragraph of no more than 50 words.
   - **Solution Summary:** High-level approach to solving the issue in 2–3 sentences. If `arch.md` does not exist, omit this field.
   - **Change Scope:** Based on `arch.md` module structure. If `arch.md` does not exist, omit this section entirely — do NOT scan the codebase.

   Subagents run in parallel and write their digested tickets directly to `{{CWD}}/tmp/{issue_no}_ticket.md` using the output format below.

5. **Report results.** Once all tickets are written, list each issue ID and its ticket file path.

## Output Format

Write each ticket to `{{CWD}}/tmp/{issue_no}_ticket.md` using this format:

```markdown
# {Issue_No}: Ticket Title

**Type:** Engineering Task
**Priority:** P2
**Status:** Open
**Assignee:** Vic
**Reporter:** Vic
**Parent:** GOLD-1234

---

## Problem

...

## Expected Behavior

...

## Actual Behavior

...

---

## Comments

Condense all comments into a single coherent paragraph of no more than 50 words.

## Solution Summary

High-level approach to solving this issue in 2–3 sentences. Describe what will change and why, without going into task-level detail.

## Change Scope

| Module | Description | Change Scope |
|--------|-------------|--------------|
| server name | server description | change scope |

```
