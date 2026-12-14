// Embed the offline UI and the licenses of its bundled modules in the demo.
import { readdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";

const result = await Bun.build({
  entrypoints: ["chat.jsx"], target: "browser", format: "iife", minify: true,
  define: { "process.env.NODE_ENV": '"production"' }, metafile: true,
});
if (!result.success) throw new AggregateError(result.logs, "Chat build failed");
const notices = [await readFile("LICENSE.shadcn", "utf8")];
const roots = new Set(Object.keys(result.metafile.inputs)
  .map(file => file.match(/^(.*node_modules\/(?:@[^/]+\/)?[^/]+)\//)?.[1]).filter(Boolean));
for (const dir of [...roots].sort()) {
  const pkg = JSON.parse(await readFile(join(dir, "package.json"), "utf8"));
  const files = (await readdir(dir)).filter(name => /^(?:license|licence|copying|notice)(?:[.-]|$)/i.test(name));
  const texts = await Promise.all(files.map(name => readFile(join(dir, name), "utf8")));
  notices.push([pkg.name + " " + pkg.version + " · " + pkg.license, ...texts].join("\n"));
}
const js = "/*!\n" + notices.join("\n\n").replaceAll("*/", "* /") + "\n*/\n" + await result.outputs[0].text();
const page = "../../../docs/features/session-inspector/custodian-demo.html";
const html = await readFile(page, "utf8");
const marker = /<script data-bundle="inspection-chat">[\s\S]*?<\/script>/;
if (!marker.test(html)) throw new Error("Missing inspection chat bundle marker");
await writeFile(page, html.replace(marker, () => '<script data-bundle="inspection-chat">\n' +
  js.replace(/<\/script/gi, "<\\/script") + "\n</script>"));
