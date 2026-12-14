"""One private stdio app-server connection per inspection turn."""
import json
import uuid


def command():
    args = ["codex", "app-server", "--listen", "stdio://", "-c", "mcp_servers={}",
            "-c", "web_search=\"disabled\"", "-c", "project_doc_max_bytes=0"]
    for feature in ("shell_tool", "unified_exec", "apps", "plugins", "multi_agent", "in_app_browser"):
        args += ["--disable", feature]
    return args


def run_turn(proc, workspace, thread, prompt, schema, emit):
    def send(method, params, number=None):
        msg = {"method": method, "params": params}
        if number is not None:
            msg["id"] = number
        proc.stdin.write(json.dumps(msg) + "\n")
        proc.stdin.flush()

    send("initialize", {"clientInfo": {"name": "custodian", "version": "0.1"},
                        "capabilities": {"experimentalApi": True}}, 1)
    actual_thread = turn_id = message_id = answer = None
    for line in proc.stdout:
        msg = json.loads(line)
        if "error" in msg:
            raise ValueError("app-server rejected request")
        if "result" in msg:
            if msg["id"] == 1:
                send("initialized", {})
                params = {"cwd": str(workspace), "sandbox": "read-only", "approvalPolicy": "never",
                          "environments": []}
                if thread:
                    params["threadId"] = thread
                send("thread/resume" if thread else "thread/start", params, 2)
            elif msg["id"] == 2:
                actual_thread = str(uuid.UUID(msg["result"]["thread"]["id"]))
                if thread and actual_thread != thread:
                    raise ValueError("wrong thread")
                emit(progress="正在核对已提供的材料…")
                send("turn/start", {"threadId": actual_thread, "input": [
                    {"type": "text", "text": prompt, "text_elements": []}], "outputSchema": schema}, 3)
            elif msg["id"] == 3:
                turn_id = msg["result"]["turn"]["id"]
            continue
        if "id" in msg:
            raise ValueError("unexpected tool or approval request")
        method, params = msg.get("method"), msg.get("params", {})
        if not actual_thread or params.get("threadId") != actual_thread:
            continue
        if method == "turn/started":
            turn_id = params["turn"]["id"]
        if method == "turn/completed" and params["turn"]["id"] == turn_id:
            if params["turn"]["status"] == "completed" and answer:
                return actual_thread, json.loads(answer)
            raise ValueError("turn did not complete")
        if params.get("turnId") != turn_id:
            continue
        item = params.get("item", {})
        if item.get("type") == "agentMessage" and item.get("phase") != "commentary":
            if method == "item/started":
                message_id = item["id"]
            elif method == "item/completed":
                answer = item["text"]
        if method == "item/agentMessage/delta" and params["itemId"] == message_id:
            emit(delta=params["delta"])
    raise ValueError("incomplete Codex stream")
