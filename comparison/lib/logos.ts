import { resolve } from "node:path";

const WIKI_API = "https://en.wikipedia.org/w/api.php";
const WIKI_USER_AGENT = "SPAMM-ComparisonGenerator/1.0 (https://yano.markets)";
const LOGO_FILENAME_RE = /(logo|crest|badge|emblem|shield|insignia).*\.(svg|png)$/i;
const SKIP_FILENAME_RE = /(kit_|jersey|flag_of|commons-logo|wiki|ambox|padlock|edit-clear|question_book|stub|map|stadium|ground)/i;
const YEAR_RANGE_RE = /(18|19|20)\d{2}\s*[-–—]\s*\d{2,4}/;

type WikiSearchResponse = {
   query?: {
      search?: Array<{ title: string; snippet: string }>;
   };
};

type WikiPageImagesResponse = {
   query?: {
      pages?: Record<
         string,
         {
            title?: string;
            thumbnail?: { source?: string };
            images?: Array<{ title: string }>;
         }
      >;
   };
};

type WikiImageInfoResponse = {
   query?: {
      pages?: Record<
         string,
         {
            imageinfo?: Array<{ thumburl?: string; url?: string }>;
         }
      >;
   };
};

async function wikiFetchJson<T>(params: Record<string, string>): Promise<T | null> {
   const qs = new URLSearchParams({ ...params, format: "json" });
   const res = await fetch(`${WIKI_API}?${qs.toString()}`, {
      headers: { "User-Agent": WIKI_USER_AGENT },
   });
   if (!res.ok) {
      return null;
   }
   return (await res.json()) as T;
}

export async function fetchImageAsDataUri(url: string): Promise<string | null> {
   const res = await fetch(url, {
      headers: { "User-Agent": WIKI_USER_AGENT },
   });
   if (!res.ok) {
      return null;
   }
   const contentType = res.headers.get("content-type")?.split(";")[0]?.trim() || "image/png";
   if (!contentType.startsWith("image/")) {
      return null;
   }
   const bytes = new Uint8Array(await res.arrayBuffer());
   const b64 = Buffer.from(bytes).toString("base64");
   return `data:${contentType};base64,${b64}`;
}

async function findWikipediaPageTitle(teamName: string): Promise<string | null> {
   const queries = [teamName, `${teamName} F.C.`];
   for (const q of queries) {
      const data = await wikiFetchJson<WikiSearchResponse>({
         action: "query",
         list: "search",
         srsearch: q,
         srlimit: "5",
      });
      const hits = data?.query?.search ?? [];
      if (hits.length === 0) {
         continue;
      }
      const sportsHit = hits.find((h) =>
         /(football club|basketball|baseball|hockey|nfl|nba|mlb|nhl|soccer|club|team|fc|f\.c\.|esports)/i.test(
            `${h.title} ${h.snippet}`,
         ),
      );
      if (sportsHit) {
         return sportsHit.title;
      }
      if (q === teamName) {
         return hits[0]!.title;
      }
   }
   return null;
}

async function fetchFileThumbUrl(fileTitle: string): Promise<string | null> {
   const data = await wikiFetchJson<WikiImageInfoResponse>({
      action: "query",
      titles: fileTitle,
      prop: "imageinfo",
      iiprop: "url",
      iiurlwidth: "256",
   });
   const pages = data?.query?.pages;
   if (!pages) {
      return null;
   }
   const page = Object.values(pages)[0];
   const info = page?.imageinfo?.[0];
   return info?.thumburl ?? info?.url ?? null;
}

function logoCandidateScore(fileTitle: string): number {
   const name = fileTitle.replace(/^File:/i, "");
   let score = 0;
   if (!YEAR_RANGE_RE.test(name)) {
      score += 2;
   }
   if (/\.svg$/i.test(name)) {
      score += 1;
   }
   return score;
}

export async function fetchTeamLogoFromWikiTitle(title: string): Promise<string> {
   try {
      const data = await wikiFetchJson<WikiPageImagesResponse>({
         action: "query",
         titles: title,
         prop: "pageimages|images",
         pithumbsize: "256",
         imlimit: "500",
      });
      const pages = data?.query?.pages;
      if (!pages) {
         return "";
      }
      const page = Object.values(pages)[0];
      const images = page?.images ?? [];

      const logoFile = images
         .filter((img) => {
            const name = img.title.replace(/^File:/i, "");
            return LOGO_FILENAME_RE.test(name) && !SKIP_FILENAME_RE.test(name);
         })
         .sort((a, b) => logoCandidateScore(b.title) - logoCandidateScore(a.title))[0];

      const imageUrl = logoFile
         ? await fetchFileThumbUrl(logoFile.title)
         : (page?.thumbnail?.source ?? null);

      if (!imageUrl) {
         return "";
      }
      return (await fetchImageAsDataUri(imageUrl)) ?? "";
   } catch {
      return "";
   }
}

export async function fetchTeamLogoDataUri(teamName: string): Promise<string> {
   try {
      const title = await findWikipediaPageTitle(teamName);
      if (!title) {
         return "";
      }
      return await fetchTeamLogoFromWikiTitle(title);
   } catch {
      return "";
   }
}

export async function fetchTeamLogoFromInput(input: string): Promise<string> {
   const trimmed = input.trim();
   if (!trimmed) {
      return "";
   }

   try {
      const url = new URL(trimmed);
      if (url.hostname.endsWith("wikipedia.org")) {
         const match = url.pathname.match(/^\/wiki\/(.+)$/);
         if (match?.[1]) {
            const title = decodeURIComponent(match[1]).replace(/_/g, " ");
            if (/^File:/i.test(title)) {
               const thumbUrl = await fetchFileThumbUrl(title);
               return thumbUrl ? ((await fetchImageAsDataUri(thumbUrl)) ?? "") : "";
            }
            return await fetchTeamLogoFromWikiTitle(title);
         }
      }
      return (await fetchImageAsDataUri(trimmed)) ?? "";
   } catch {
      return await fetchTeamLogoFromWikiTitle(trimmed);
   }
}

export async function loadLocalImageDataUri(filePath: string): Promise<string> {
   try {
      const file = Bun.file(filePath);
      if (!(await file.exists())) {
         return "";
      }
      const bytes = new Uint8Array(await file.arrayBuffer());
      const ext = filePath.toLowerCase().endsWith(".svg") ? "image/svg+xml" : "image/png";
      return `data:${ext};base64,${Buffer.from(bytes).toString("base64")}`;
   } catch {
      return "";
   }
}

export async function loadAsmLogoDataUri(): Promise<string> {
   const logoPath = resolve(import.meta.dir, "../../ui/public/favicon.png");
   return loadLocalImageDataUri(logoPath);
}
