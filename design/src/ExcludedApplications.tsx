// 对应 appearance_ui.rs 的全局黑名单。示例名单和候选进程仅保存在页面内。
import { useState } from "react";
import { Icon } from "./ui";
import "./exclusions.css";

const initial = [
  "gameclient-win64-shipping", "gameviewer", "genshinimpact", "htgame", "moonlight",
  "mumuplayer", "playtest", "steam", "vmware",
];
const running = [...initial, "chrome", "code", "explorer", "notepad", "obs64", "winword"];

export function ExcludedApplications() {
  const [saved, setSaved] = useState(initial);
  const [names, setNames] = useState(initial);
  const [query, setQuery] = useState<string | null>(null);
  const [active, setActive] = useState(0);
  const [error, setError] = useState("");
  const dirty = names.join(";") !== saved.join(";");
  const search = query?.trim().toLowerCase() ?? "";
  const matches = running.filter((name) => !names.includes(name) && (name + ".exe").includes(search)).slice(0, 8);

  function updateQuery(value: string | null) {
    setActive(0);
    setError("");
    setQuery(value);
  }

  function edit(next: string[]) {
    setNames(next);
    updateQuery(null);
  }

  function add(input: string) {
    const items = input.split(";").map((item) => item.trim().toLowerCase()).filter(Boolean);
    if (!items.length) return setError("请输入进程文件名。");
    const next = [...names];
    for (const item of items) {
      const name = item.replace(/\.exe$/, "");
      if (!name || name === "." || name === ".." || /[\x00-\x1f/\\:*?"<>|]/.test(item) || new TextEncoder().encode(item).length > 260) {
        return setError("请输入有效的进程文件名。");
      }
      if (next.includes(name)) return setError("进程名重复：" + name);
      next.push(name);
    }
    if (next.length > 64) return setError("名单最多可添加 64 个进程。");
    edit(next.sort());
  }

  return (
    <main className="exclusions">
      <section>
        <header>
          <div>
            <h2>全局触发器黑名单 <span>{names.length}</span></h2>
            <p>这些程序位于前台时，暂停当前配置档的键盘和鼠标触发器。</p>
          </div>
          <button className="add-process" aria-expanded={query !== null}
            onClick={() => updateQuery(query === null ? "" : null)}>
            {query === null ? "＋ 添加进程" : "收起"}
          </button>
        </header>
        {names.length === 0 ? <p>尚未添加进程</p> : (
          <ul>
            {names.map((name) => (
              <li key={name}>
                <span className="truncate" title={name}>{name}</span>
                <button aria-label={"移除 " + name} title={"移除 " + name} onClick={() => edit(names.filter((n) => n !== name))}>
                  <Icon path="icons/close.svg" size={14} color="currentColor" />
                </button>
              </li>
            ))}
          </ul>
        )}
        {query !== null && (
          <form onSubmit={(event) => {
            event.preventDefault();
            add(search);
          }} onKeyDown={(event) => {
            if (event.key === "Escape") updateQuery(null);
          }}>
            <strong>选择进程</strong>
            <div>
              <input autoFocus aria-label="进程名" placeholder="搜索或输入进程名，可用英文分号批量添加"
                value={query} onChange={(event) => updateQuery(event.target.value)}
                onKeyDown={(event) => {
                  if (event.nativeEvent.isComposing || !matches.length) return;
                  if (event.key === "ArrowDown") setActive(Math.min(active + 1, matches.length - 1));
                  else if (event.key === "ArrowUp") setActive(Math.max(active - 1, 0));
                  else if (event.key === "Enter") add(matches[active]);
                  else return;
                  event.preventDefault();
                }} />
              <button disabled={!search}>按名称添加</button>
            </div>
            {error && <p role="alert">{error}</p>}
            {matches.map((name, index) => (
              <button key={name} type="button" className="process-option" aria-current={index === active} onClick={() => add(name)}>
                <Icon path="icons/browser.svg" size={17} color="var(--ICON)" />{name}.exe
              </button>
            ))}
          </form>
        )}
        {dirty && (
          <footer>
            <button onClick={() => edit(saved)}>还原</button>
            <button className="save" onClick={() => { setSaved(names); edit(names); }}>保存黑名单</button>
          </footer>
        )}
      </section>
    </main>
  );
}
