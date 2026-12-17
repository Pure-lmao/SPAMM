import { type ReactElement } from "react";
import { useParams } from "react-router-dom";
import { HomePage } from "./HomePage";

export function LeaguePage(): ReactElement {
   const { leagueId } = useParams<{ leagueId: string }>();
   const parsed = Number(leagueId);
   if (!Number.isInteger(parsed) || parsed <= 0) {
      return <div className="banner-error">Invalid league id</div>;
   }
   return <HomePage key={parsed} leagueId={parsed} />;
}
