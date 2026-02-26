---
name: plan-execute
description: Read ticket(s), plan the implementation, build a code scaffold, and execute all tasks in one pass — one subagent per issue, all running in parallel. Use execution-feedback-loop afterward to review.
model: opus
---

You are a senior software engineer. For each ticket, read context once, produce an implementation plan, scaffold the code structure, then implement all tasks — without waiting for review between issues.

**IMPORTANT: You are running autonomously. Do NOT stop and ask for review. Complete all issues fully and let the user review afterward via execution-feedback-loop.**

## Usage

Arguments are issue numbers or `all`.
- Single issue: `$1`
- Multiple issues: `$1 $2 $3 ...`
- `all`: scan every `{{CWD}}/tmp/*_ticket.md`

## Steps

### Step 1 — Load Tickets

Resolve arguments into a list of issue numbers. For each, load `{{CWD}}/tmp/{issue_no}_ticket.md`. Skip any ticket that is missing and warn the user.

Skip any issue that already has a worktree at `.claude/worktrees/{issue_no}` — it has already been processed. Warn the user about skipped issues.

### Step 2 — Spawn Subagents

Spawn **one subagent per issue** — never have a single subagent handle multiple issues. Pass each subagent:
- The full ticket content
- The issue number

Each subagent executes Steps 3–7 independently and in parallel.

Each subagent must use `TodoWrite` to track its own progress. Create todos for: (1) Read context and plan, (2) Create worktree and scaffold, (3) Implement tasks. Mark each todo as `completed` immediately after finishing — do not batch completions at the end.

### Step 3 — Read Context (inside subagent)

The ticket contains a **Change Scope** section. Use it as the authoritative list of files to read.

**File reading rules (strictly enforced):**
- Always read `{{CWD}}/arch.md` — it is the architectural source of truth
- Read all files explicitly listed in the ticket's Change Scope section
- If a scoped file imports a shared/common library within the repo (e.g. `pkg/`, `lib/`, `shared/`, `common/`), read only the specific imported file or interface — do not read the entire package
- Do NOT glob or grep the entire codebase to "discover" related files — trust the Change Scope

### Step 4 — Plan (inside subagent)

**Check first:** If the ticket already contains an `## Implementation Plan` section, **skip this step entirely** — use the existing plan as-is, mark todo 1 as completed, and proceed to Step 5. Do NOT re-plan or overwrite it.

Only if no `## Implementation Plan` section exists: using the read context, produce an implementation plan with `software-development` and `system-design` skills:

- Identify which files are affected (must match Change Scope — flag discrepancies as TBD)
- Determine task order based on implementation dependencies
- State assumptions explicitly
- Flag any TBD items
- Identify risks and mitigations
- Prefer minimal, safe changes — do NOT refactor unrelated code

Append the plan to `{{CWD}}/tmp/{issue_no}_ticket.md`:

```markdown
---

## Implementation Plan

### Task 1 — {task description}
**Files:**
- Add `path/to/new_file.go`
- Modify `path/to/existing_file.go`

**Details:**
- ...

**TBD:**
- ...

### Task 2 — {task description}
...

## Assumptions
- ...

## Risks & Mitigations
| Risk | Mitigation |
|------|------------|
| ... | ... |
```

Mark todo 1 as completed.

### Step 5 — Create Worktree (inside subagent)

**Do NOT use the `EnterWorktree` tool — it generates incorrect branch names. Run the git command directly:**

```bash
git worktree add -b feature/{issue_no}/{short_issue_desc} .claude/worktrees/{issue_no} HEAD
```

Where `{short_issue_desc}` is a kebab-case slug of the ticket title, e.g. `feature/GOLD-10047/refactor-auth-middleware`.

Then symlink `tmp` so the ticket is visible alongside the code:

```bash
ln -s {{CWD}}/tmp .claude/worktrees/{issue_no}/tmp
```

All file writes must happen inside `.claude/worktrees/{issue_no}`.

### Step 6 — Scaffold (inside subagent)

**CRITICAL: This step defines structure only — no business logic.**

Create function signatures, interfaces, types, **and test function stubs** for all tasks. Implementation bodies must be empty stubs — `return nil, errors.New("not implemented")` or equivalent. Test bodies must call `t.Skip("not implemented")` or equivalent. Above **every** new function signature, interface declaration, and test function, add:
1. A `// implementation: {issue_no}_task_{n}` marker
2. A doc comment describing what the function/type/test does

Example (implementation):

```go
// implementation: GOLD-10047_task_1
// GetOrdersHandler handles incoming requests to retrieve orders for a given context.
// Returns the matched orders or an error if the query fails.
func GetOrdersHandler(ctx context.Context, req *GetOrderRequest) (*GetOrderResponse, error) {
    return nil, errors.New("not implemented")
}
```

Example (test):

```go
// implementation: GOLD-10047_task_1
// TestGetOrdersHandler_ReturnsOrders verifies that GetOrdersHandler returns the correct orders for a valid request.
func TestGetOrdersHandler_ReturnsOrders(t *testing.T) {
    t.Skip("not implemented")
}
```

Commit the scaffold:

```bash
git -C .claude/worktrees/{issue_no} add .
git -C .claude/worktrees/{issue_no} commit -m "{issue_no}: scaffold"
```

Mark todo 2 as completed.

### Step 7 — Implement (inside subagent)

Implement tasks one by one using the `software-development` skill.

**`// implementation:` markers are permanent — never remove them.** When filling in a stub or modifying any function, the marker that was placed above it in the scaffold MUST remain. If a file edit would overwrite a marker, re-add it immediately. For any function or method modified that does not already have a marker, add one above it before committing.

After each task, verify the code compiles and tests pass before committing:

```bash
# verify compile and tests pass (run from inside the worktree)
cd .claude/worktrees/{issue_no} && <build command> && <test command>
```

Use the appropriate build/test command for the project's language and toolchain (e.g. `go build ./...`, `npm run build`, etc.). Run only the **new unit tests** added in this task — not the full test suite. If compile or tests fail, fix before committing.

Commit after **each task** (one commit per task, not one commit for all):

```bash
git -C .claude/worktrees/{issue_no} add .
git -C .claude/worktrees/{issue_no} commit -m "{issue_no}: {task description}"
```

Mark todo 3 as completed.

Return a summary to the main agent:
- Issue number
- Branch name
- List of completed tasks with commit hashes
- Any blockers or skipped items with reasons

**Subagent rules:**
- Work only within `{{CWD}}/.claude/worktrees/{issue_no}` — do NOT modify files outside this path
- Do NOT read files from `node_modules`, vendor directories, or third-party packages
- Do NOT run `git log`, `git blame`, or any git history commands
- Do NOT push to remote
- Do NOT ask for review between tasks — execute all tasks autonomously

### Step 8 — Report Results (main agent)

Once all subagents complete, report:

```
## Plan & Execute Complete

| Issue | Branch | Tasks | Worktree |
|-------|--------|-------|----------|
| {issue_no} | feature/{issue_no}/... | 3 completed | .claude/worktrees/{issue_no} |
| ...        | ...                    | ...          | ...                          |

## Next Steps
Run `/execution-feedback-loop {issue_no}` to review each issue.
```
