// The Goals panel: the open goals of each crate, function by function, from rattle-ls's
// `rattle/goals`. This file has no import of `vscode`'s UI state, so that tests can build the tree.

/**
 * @typedef {{ name: string, summary: string, statement: string, notes: string[], location: any }} Goal
 * @typedef {{ name: string, compilerName: string, location: any, status: string, goals: Goal[], facts: string[] }} Fn
 * @typedef {{ label: string, name: string, state: string, mode: string, seconds: number, errors: number, functions: Fn[] }} Crate
 */

/** A term as the code has it: `self.cents`, for the compiler's `known.args.self.cents`. */
function plain(term) {
  return term.replace(/\b(known\.)?args\./g, "").replace(/\bknown\./g, "");
}

/** A statement for a row: the claim of `⟦claim⟧ where x = .., ..`. The tooltip has it whole. */
function claim(statement) {
  const m = /^⟦(.*)⟧ where /.exec(statement);
  return plain(m ? m[1] : statement);
}

/** The values that break a goal, from the tactic's notes: "balance = 4294967295, amount = 1". */
function counterexample(goal) {
  const note = goal.notes.find((n) => /^at `/.test(n));
  if (!note) return undefined;
  const values = [...note.matchAll(/`([^`]+)` = `([^`]+)`/g)]
    // Of what the code names, not of the prover's own terms.
    .filter(([, name]) => /^(known\.)?[\w.-]+$/.test(name))
    .map(([, name, value]) => `${plain(name)} = ${value}`);
  return values.length ? values.join(", ") : undefined;
}

function plural(n, word) {
  return `${n} ${word}${n === 1 ? "" : "s"}`;
}

function sentence(text) {
  return text.charAt(0).toUpperCase() + text.slice(1);
}

/** The tree as plain data: what each row says, and what it does. */
function rows(crates) {
  const list = [...crates];
  if (list.length === 1) return functionRows(list[0]);
  return list.map((c) => ({ kind: "crate", label: c.name, description: summary(c), tooltip: c.label, children: functionRows(c), expanded: true }));
}

/** @param {Crate} crate */
function summary(crate) {
  const open = crate.functions.reduce((n, f) => n + f.goals.length, 0);
  const how = `${crate.mode}, ${crate.seconds.toFixed(1)} s`;
  if (open) return `${plural(open, "goal")} open (${how})`;
  if (crate.errors) return `${plural(crate.errors, "error")}: see Problems`;
  if (crate.state === "partly") return "not all proved yet";
  if (crate.state === "built") return "built, not proved";
  if (crate.state === "error") return "the check failed: see the output";
  return `proved (${how})`;
}

/** @param {Crate} crate */
function functionRows(crate) {
  const open = crate.functions.filter((f) => f.status === "open");
  const proved = crate.functions.filter((f) => f.status === "proved");
  const changed = crate.functions.filter((f) => f.status === "changed");
  const out = open.map((f) => ({
    kind: "open",
    label: f.name,
    description: plural(f.goals.length, "goal"),
    location: f.location,
    fn: f,
    expanded: true,
    children: [
      ...f.goals.map((g) => goalRow(g)),
      ...(f.facts.length
        ? [{ kind: "facts", label: "Known facts", description: String(f.facts.length), expanded: false, children: f.facts.map((t) => ({ kind: "fact", label: t, tooltip: t, children: [] })) }]
        : []),
    ],
  }));
  if (changed.length) {
    out.push({
      kind: "changed",
      label: "Changed since their proof",
      description: String(changed.length),
      tooltip: "Their text, or a contract, a type or a proof of the crate that they may rest on, is not the one that was proved.",
      expanded: false,
      children: changed.map((f) => ({ kind: "stale", label: f.name, location: f.location, fn: f, children: [] })),
    });
  }
  if (proved.length) {
    out.push({
      kind: "group",
      label: crate.mode === "build" ? "Proved" : "Proved in a trial",
      description: String(proved.length),
      expanded: open.length === 0,
      children: proved.map((f) => ({ kind: "proved", label: f.name, location: f.location, fn: f, children: [] })),
    });
  }
  return out;
}

/** @param {Goal} g */
function goalRow(g) {
  const breaks = counterexample(g);
  return {
    kind: "goal",
    label: sentence(g.summary.replace(/`/g, "")),
    description: `line ${g.location.range.start.line + 1}`,
    location: g.location,
    goal: g,
    expanded: true,
    children: [
      { kind: "statement", label: claim(g.statement), tooltip: g.statement, location: g.location, children: [] },
      ...(breaks ? [{ kind: "breaks", label: `Fails at ${breaks}`, tooltip: g.notes.join("\n"), location: g.location, children: [] }] : []),
    ],
  };
}

const ICONS = {
  open: ["error", "testing.iconFailed"],
  proved: ["pass", "testing.iconPassed"],
  group: ["pass-filled", "testing.iconPassed"],
  changed: ["history", "editorWarning.foreground"],
  stale: ["history"],
  crate: ["package"],
  goal: ["target", "testing.iconFailed"],
  statement: ["symbol-operator"],
  breaks: ["beaker", "editorWarning.foreground"],
  facts: ["list-unordered"],
};

/** The panel. `vscode` is a parameter so that a test can stand in for it. */
class GoalsPanel {
  constructor(vscode) {
    this.vscode = vscode;
    /** @type {Map<string, Crate>} */
    this.crates = new Map();
    this.changed = new vscode.EventEmitter();
    this.onDidChangeTreeData = this.changed.event;
    this.view = vscode.window.createTreeView("rattle.goals", { treeDataProvider: this, showCollapseAll: true });
    this.done = undefined;
  }

  /** @param {Crate} crate */
  take(crate) {
    this.crates.delete(crate.label);
    // The crate that was checked last comes first.
    this.crates = new Map([[crate.label, crate], ...this.crates]);
    const open = [...this.crates.values()].reduce((n, c) => n + c.functions.reduce((m, f) => m + f.goals.length, 0), 0);
    this.view.badge = open ? { value: open, tooltip: `${plural(open, "open goal")}` } : undefined;
    this.view.description = this.crates.size === 1 ? `${crate.name}: ${summary(crate)}` : undefined;
    this.changed.fire(undefined);
  }

  /** Shows that a check is running, until the next status that ends it. */
  status(state) {
    const running = state === "proving";
    if (running && !this.done) {
      this.vscode.window.withProgress({ location: { viewId: "rattle.goals" } }, () => new Promise((resolve) => (this.done = resolve)));
    } else if (!running && this.done) {
      this.done();
      this.done = undefined;
    }
  }

  getChildren(row) {
    return row ? row.children : rows(this.crates.values());
  }

  getTreeItem(row) {
    const { TreeItem, TreeItemCollapsibleState, ThemeIcon, ThemeColor, MarkdownString } = this.vscode;
    const state = !row.children.length ? TreeItemCollapsibleState.None : row.expanded ? TreeItemCollapsibleState.Expanded : TreeItemCollapsibleState.Collapsed;
    const item = new TreeItem(row.label, state);
    item.description = row.description;
    const icon = ICONS[row.kind];
    if (icon) item.iconPath = new ThemeIcon(icon[0], icon[1] && new ThemeColor(icon[1]));
    // The menus of package.json go by this.
    item.contextValue = row.fn ? "function" : row.kind;
    if (row.goal) {
      const md = new MarkdownString();
      md.appendMarkdown(`${row.goal.summary} (goal \`${row.goal.name}\`)\n`);
      md.appendCodeblock(row.goal.statement, "antt");
      for (const n of row.goal.notes) md.appendMarkdown(`\n${n}\n`);
      item.tooltip = md;
    } else if (row.tooltip) {
      item.tooltip = row.tooltip;
    }
    if (row.location) {
      const l = row.location;
      item.command = {
        title: "Go to it",
        command: "rattle.goals.open",
        arguments: [l],
      };
    }
    return item;
  }

  dispose() {
    this.done?.();
    this.view.dispose();
    this.changed.dispose();
  }
}

module.exports = { GoalsPanel, rows, summary, counterexample };
