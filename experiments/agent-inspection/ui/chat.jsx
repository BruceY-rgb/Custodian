import React from "react";
import { createRoot } from "react-dom/client";
import { flushSync } from "react-dom";
import { Streamdown } from "streamdown";
import { parse } from "partial-json";

// shadcn/ui Input Group primitives, adapted to the prototype's CSS tokens.
// Upstream registry: styles/new-york-v4/input-group (MIT).
function InputGroup({ children }) {
  return <div role="group" data-slot="input-group">{children}</div>;
}
function InputGroupTextarea(props) {
  return <textarea data-slot="input-group-control" {...props} />;
}
function InputGroupButton({ children, ...props }) {
  return <button data-slot="input-group-button" {...props}>{children}</button>;
}

function PromptInput({ busy, initial, canAsk }) {
  const [value, setValue] = React.useState(initial || "");
  return <form id="inspectionQuestion">
    <label htmlFor="askInspection">在 Custodian 中追问</label>
    <InputGroup>
      <InputGroupTextarea id="askInspection" rows={2} maxLength={1200} required
        value={value} onChange={e => setValue(e.target.value)} disabled={busy || !canAsk}
        placeholder={busy ? "正在核查已提供的材料…" : "继续询问依据或文件内容…"}
        onKeyDown={e => {
          if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing && e.keyCode !== 229) {
            e.preventDefault();
            if (value.trim()) e.currentTarget.form.requestSubmit();
          }
        }} />
      <div data-slot="input-group-addon" data-align="block-end">
        <span>{busy ? "正在回答" : "Shift + Enter 换行"}</span>
        {busy ? <InputGroupButton type="button" data-act="inspection-cancel" aria-label="停止回答">■</InputGroupButton>
          : <InputGroupButton type="submit" disabled={!value.trim() || !canAsk} aria-label="发送追问">↑</InputGroupButton>}
      </div>
    </InputGroup>
  </form>;
}

const markdownElements = ["p", "strong", "em", "code", "pre", "ul", "ol", "li", "del", "blockquote", "br"];
function Response({ answer, busy, target }) {
  if (!answer) return null;
  return <section className="inspect-result" aria-label="核查回答" aria-busy={busy}>
    <strong className="chat-verdict">{answer.verdict}</strong>
    <small>{target}</small>
    {answer.evidence.length > 0 && <><h4>判断依据</h4><ul>{answer.evidence.map((line, i) =>
      <li key={i}><Streamdown mode={busy ? "streaming" : "static"} isAnimating={busy}
        controls={false} allowedElements={markdownElements} skipHtml>{line}</Streamdown></li>)}</ul></>}
  </section>;
}

function Chat({ answer, target, question, busy, progress, initial, canAsk }) {
  return <>
    {question && <div className="chat-question"><small>你的追问</small>{question}</div>}
    {busy && <p id="inspectionProgress" role="status"><i aria-hidden="true"/>{progress}</p>}
    <Response answer={answer} target={target} busy={busy} />
    {(busy || canAsk) && <PromptInput busy={busy} initial={initial} canAsk={canAsk} />}
  </>;
}
let root;
export function unmount() { if (root) { root.unmount(); root = undefined; } }
function mount(container, props) {
  root = createRoot(container);
  flushSync(() => root.render(<Chat {...props} />));
}
function update(props) { root?.render(<Chat {...props} />); }
function readPartial(text) {
  try {
    const obj = parse(text);
    if (!["建议删除", "暂缓删除", "不建议删除"].includes(obj?.verdict)) return null;
    return { verdict: obj.verdict, evidence: Array.isArray(obj.evidence)
      ? obj.evidence.filter(x => typeof x === "string" && x.length) : [] };
  } catch { return null; }
}
window.InspectionChat = { mount, update, unmount, readPartial };
