# 0015. Facts an agent learns about a project are readable by the other agents working in it

- **Status:** Proposed
- **Date:** 2026-11-28

## Context
The agents plan, Part 2 item 9 ([m4-agents.md](../milestones/m4-agents.md)), asks that what one agent learns about a project, the others know: open Codex where Claude Code worked yesterday, and Codex starts knowing what Claude Code learned. Today a fact an agent offers (`context.propose`, [m3-context.md](../milestones/m3-context.md)) has readers `[that agent, "orchestrator"]` and nobody else ever reads it unless the user edits its readers.

This doesn't change ADR-0013 (where the store lives and how it's sealed). It changes the readers rule in m3-context.md for one kind of item, so it gets its own decision. The danger is memory poisoning (architecture §4.7, threat model): a fact that came from a web page or a file in one agent's task must not reach another agent looking as if the user said it.

## Decision
**A project fact is shared within its project.** `capd` already knows each task's project (the launcher gives it when the task is created). When an agent proposes a fact, `capd` stores the task's project with it (`project`, never from the request). Another agent may then read the item when **all** of these hold, in addition to the existing rules' alternative (being named in `readers`):

1. the item's category is `projects`;
2. its trust is `agent_inferred` or `user_entered`, never `untrusted_content`: a fact proposed from a tainted task (one that read web pages, files from outside, or untrusted context) stays with its author and the orchestrator;
3. its sensitivity is `normal`;
4. the reading task's project is the item's project, exactly (canonical paths): agents the user let into that project, and only there;
5. the reader holds the `context:projects` grant, as every context read already requires ("Projects readable", architecture §4.4);
6. the user hasn't walled the reader off from the item's author.

**Facts about the user** (`profile`, `people`, `notes`) are unchanged: only the readers the user picks.

**Facts keep their source.** Every item an agent is given carries `source` (who offered it), `trust` and now `project`, so an agent, and os-mcp's resources, can say "Claude Code noted this yesterday" rather than present it as the user's word.

**Walls.** The user can stop one agent reading another's facts: `context.wall {reader, source, walled}` on the main socket (`wx context wall READER SOURCE`, `wx context unwall …`), listed by `context.walls`. Walls are kept in the sealed store with the items. They apply to the project rule above; an item whose `readers` the user set by hand is the user's own choice and isn't affected.

## Alternatives considered
- **Share every agent-offered fact with every agent.** Simplest, but hands one task's poisoned guess to every agent, and facts about the user would leak across agents the user picked separately.
- **Ask the user per fact.** Safe, but it's a confirm step for every fact, which the plan rules out; the user can still see, correct and delete each one in Settings > Context.
- **Share by agent pairs the user sets up.** More control, but nothing would be shared until the user configures it, which defeats "Codex starts knowing".

## Consequences
- Agents working in the same project see each other's project facts through `context.list`/`read` and os-mcp's `resources/list`, with no new agent-side method.
- A tainted task's facts never travel. An agent can still be wrong in good faith; trust says `agent_inferred`, and the user can correct or delete it.
- The store file's plaintext gains an optional `walls` list; old files load unchanged.
- Settings > Activity (what each agent shared and read, from `read_by`) and Settings > Context (walls, corrections) need their screens; previews first.
