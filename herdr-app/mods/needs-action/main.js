import { View, div, svg } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";
import { agents, checking, hc, layout, nextCommand, openOverlay, run, setShared, shared, theme, window } from "herdr";
import { AgentList, groupedBySpace } from "./agents.js";
import { SIDEBAR, DEFAULT_SIDEBAR_WIDTH, expanded, findNode, toggleSidebar } from "./sidebar.js";

function icon(name, size) {
  return svg(`mods/workspace-chrome/${name}.svg`).size(size).flex_none();
}

export default class NeedsActionAgents extends View {
  init(_props, cx) {
    const persist = !checking();
    this.agents = new AgentList(cx, persist);
    if (persist) {
      cx.spawn(async cx => {
        for (;;) {
          const cmd = await nextCommand();
          if (cmd === "toggle-needs-review") this.agents.toggleFocusedNeedsReview(cx);
        }
      });
    }
    if (shared("herd.enabled") && persist && !shared("herd.discoveryDismissed")) {
      const refresh = cx => {
        if (!window()?.visible || this.loadingHerd || this.herdUnsupported || shared("herd.discoveryDismissed")) return;
        this.loadingHerd = true;
        cx.spawn(async cx => {
          try {
            const result = await hc(["--json", "network", "status"]);
            let status = null;
            try { status = JSON.parse(result.stdout || result.stderr); } catch {}
            if (result.code !== 0) {
              const kind = status?.error?.kind;
              if (!status || ["usage", "unknown_method", "method_not_found"].includes(kind)) {
                this.herdUnsupported = true;
              }
              return;
            }
            this.unpaired = status.joined === false && status.sync_state !== "removed";
            if (status.joined) setShared("herd.discoveryDismissed", true);
            cx.notify();
          } catch {} finally { this.loadingHerd = false; }
        });
      };
      refresh(cx);
      cx.timer.every(60000, refresh);
    }
  }

  button(t, id, glyph, label, action) {
    return h_flex().id(id).size(26).flex_none().items_center().justify_center().rounded(7)
      .text_color(t.dim).hover(s => s.bg(t.hover).text_color(t.foreground)).cursor_pointer().tooltip(label)
      .on_mouse_down("left", (_e, cx) => cx.stop_propagation()).on_click(action).child(icon(glyph, 15));
  }

  // "Agents 12": the window has no status row to count them. Grouped by space, no
  // "Needs you" group says how many need you, so the heading does.
  agentsTitle(t) {
    const list = agents();
    const needs = groupedBySpace() ? list.filter(a => a.status === "blocked").length : 0;
    return h_flex().gap(6).items_center().child("Agents")
      .when(list.length > 0, el => el.child(div().text_color(t.dim).opacity(0.8).child(String(list.length))))
      .when(needs > 0, el => el.child(div().text_color(t.blocked).child(`${needs} ${needs === 1 ? "needs" : "need"} you`)));
  }

  heading(t, title) {
    return h_flex().h(30).flex_none().px(8).items_center().justify_between()
      .text_size(11.5).font_medium().text_color(t.dim).child(title);
  }

  herdDiscovery(t) {
    return v_flex().id("herd-discovery").flex_none().mx(8).mb(7).p(8).gap(4).rounded(8)
      .bg(t.raised).border_1().border_color(t.border)
      .child(h_flex().items_start().gap(5)
        .child(div().flex_1().min_w(0).font_medium().text_size(12).text_color(t.foreground).child("Reach your spaces from anywhere"))
        .child(this.button(t, "herd-discovery-dismiss", "x", "Dismiss herd setup", () => setShared("herd.discoveryDismissed", true)).size(19)))
      .child(div().text_size(11.5).line_height("15px").text_color(t.muted).child("Pair your phone or other computers without SSH config."))
      .child(div().id("herd-discovery-setup").self_start().px(7).py(3).rounded(5).bg(t.hover).text_size(11.5)
        .text_color(t.foreground).cursor_pointer().hover(s => s.bg(t.selected))
        .on_click(() => run("mod.open", { name: "machine-add" })).child("Set up"));
  }

  render() {
    const t = theme();
    const root = layout();
    const node = findNode(root, SIDEBAR.id);
    const width = node?.size?.px ?? DEFAULT_SIDEBAR_WIDTH;
    const narrow = !expanded(width);
    const grouped = groupedBySpace();
    const sort = this.button(t, "sheet-agent-sort", grouped ? "layers" : "clock",
      `Sort agents: ${grouped ? "Grouped by space" : "Priority"}`,
      () => openOverlay({ mod: "agents", kind: "popup", width: 200, height: 140, props: { sortMenu: true } }));
    return v_flex().size_full().min_h(0).text_size(13)
      .when(!narrow, el => el.child(this.heading(t, this.agentsTitle(t)).mx(8).mt(6).child(sort)))
      .when(!narrow && agents().length === 0, el => el.child(div().px(16).text_size(12).line_height("18px").text_color(t.dim)
        .tooltip("Older versions and agents inside tmux may not report it.")
        .child("Agents show up here once they report their status.")))
      .child(v_flex().id("sheet-agents").flex_1().min_h(0).px(narrow ? 0 : 8)
        .overflow_y_scrollbar().mode("hover").children(this.agents.rows(t, narrow)))
      .when(!narrow && this.unpaired && !shared("herd.discoveryDismissed"), el => el.child(this.herdDiscovery(t)))
      .when(narrow, el => el.child(h_flex().h(28).flex_none().items_center().justify_center()
        .child(div().id("sheet-agents-expand").text_color(t.dim).hover(s => s.text_color(t.foreground)).tooltip("Expand sidebar")
          .on_click(toggleSidebar).child("»"))));
  }
}
