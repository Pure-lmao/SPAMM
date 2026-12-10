import type { ComparisonData } from "./types";

const DATA_SCRIPT_RE = /(<script id="comparison-data" type="application\/json">\r?\n)([\s\S]*?)(\r?\n\s*<\/script>)/;

export async function readComparisonHtml(htmlPath: string): Promise<{ html: string; data: ComparisonData }> {
   const html = await Bun.file(htmlPath).text();
   const match = html.match(DATA_SCRIPT_RE);
   if (!match) {
      throw new Error(`Could not find <script id="comparison-data"> block in ${htmlPath}`);
   }
   const data = JSON.parse(match[2]!) as ComparisonData;
   return { html, data };
}

export async function writeComparisonHtml(
   htmlPath: string,
   html: string,
   data: ComparisonData,
): Promise<void> {
   const serialized = JSON.stringify(data, null, 2).replace(/<\//g, "<\\/");
   const updated = html.replace(DATA_SCRIPT_RE, (_, open: string, _body: string, close: string) => {
      return `${open}${serialized}${close}`;
   });
   if (updated === html && !html.includes(serialized)) {
      throw new Error(`Failed to update comparison data block in ${htmlPath}`);
   }
   await Bun.write(htmlPath, updated);
}
