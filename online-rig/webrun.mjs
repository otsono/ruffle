// webrun.mjs URL DONE_EXPRESSION [SECONDS] : open URL in headless Chrome, wait until the JavaScript
// DONE_EXPRESSION is true in the page (or SECONDS pass, default 30), then print window.traces and
// any console errors. waits on the page's own state through the DevTools protocol, with a short
// poll (the protocol has no event for "this expression became true").
import { spawn } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const [url, done, seconds = "30"] = process.argv.slice(2);
const chrome = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const profile = mkdtempSync(join(tmpdir(), "webrun-"));
const child = spawn(chrome, [
    "--headless=new", "--remote-debugging-port=0", `--user-data-dir=${profile}`,
    "--no-first-run", "--no-default-browser-check", "--mute-audio",
    "--disable-background-timer-throttling", "--disable-renderer-backgrounding",
    "--disable-backgrounding-occluded-windows", "--enable-unsafe-swiftshader",
    "about:blank",
], { stdio: ["ignore", "ignore", "pipe"] });

const port = await new Promise((resolve, reject) => {
    let text = "";
    child.stderr.on("data", (chunk) => {
        text += chunk;
        const found = text.match(/DevTools listening on ws:\/\/127\.0\.0\.1:(\d+)\//);
        if (found) resolve(found[1]);
    });
    child.on("exit", () => reject(new Error("Chrome exited: " + text)));
});

const targets = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
const page = targets.find((target) => target.type === "page");
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((resolve) => ws.addEventListener("open", resolve));

let nextId = 1;
const pending = new Map();
const errors = [];
const consoleLines = [];
ws.addEventListener("message", (event) => {
    const message = JSON.parse(event.data);
    if (message.id && pending.has(message.id)) {
        pending.get(message.id)(message.result);
        pending.delete(message.id);
    } else if (message.method === "Runtime.exceptionThrown") {
        errors.push(message.params.exceptionDetails.exception?.description ?? "exception");
    } else if (message.method === "Runtime.consoleAPICalled") {
        const text = message.params.args.map((arg) => arg.value ?? arg.description).join(" ");
        consoleLines.push(text.replace(/%c/g, "").replace(/ (color|background|font-style): [^ ]*;?/g, ""));
        if (message.params.type === "error") errors.push(text);
    }
});
const send = (method, params = {}) => new Promise((resolve) => {
    const id = nextId++;
    pending.set(id, resolve);
    ws.send(JSON.stringify({ id, method, params }));
});
const evaluate = async (expression) =>
    (await send("Runtime.evaluate", { expression, returnByValue: true })).result?.value;

await send("Runtime.enable");
await send("Page.enable");
await send("Page.navigate", { url });

const end = Date.now() + Number(seconds) * 1000;
let finished = false;
while (Date.now() < end) {
    if (await evaluate(`!!window.traces && !!(${done})`)) {
        finished = true;
        break;
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
}
if (process.env.WEBRUN_SHOT) {
    const shot = await send("Page.captureScreenshot", { format: "png" });
    (await import("node:fs")).writeFileSync(process.env.WEBRUN_SHOT, Buffer.from(shot.data, "base64"));
}
if (process.env.WEBRUN_REPORT) {
    const expression = (await import("node:fs")).readFileSync(process.env.WEBRUN_REPORT, "utf8");
    console.log("REPORT: " + JSON.stringify(await evaluate(expression)));
}
const traces = (await evaluate("(window.traces || []).join('\\n')")) ?? "";
console.log(traces);
if (errors.length) console.log("ERRORS:\n" + errors.slice(0, 10).join("\n"));
if (!finished || process.env.WEBRUN_CONSOLE) console.log("CONSOLE:\n" + consoleLines.slice(-40).join("\n"));
console.log(finished ? "[done]" : `[not done after ${seconds} s]`);
child.kill();
process.exit(finished ? 0 : 1);
