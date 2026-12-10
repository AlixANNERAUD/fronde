// A CSV file as a table, when it is a simple one: rows of the same few columns. The page loads
// this module, with its parser, only when such a file is shown.

import Papa from "papaparse";
import { useMemo, type ReactNode } from "react";

const MAX_ROWS = 500;
const MAX_COLUMNS = 50;

type Props = { text: string; fallback: ReactNode };

export default function CsvTable({ text, fallback }: Props) {
  const rows = useMemo(() => {
    // One row past the limit tells that there are more.
    const parsed = Papa.parse<string[]>(text, { preview: MAX_ROWS + 1, skipEmptyLines: true });
    const columns = parsed.data[0]?.length ?? 0;
    const broken = parsed.errors.some((error) => error.code !== "UndetectableDelimiter");
    const simple =
      !broken &&
      columns > 1 &&
      columns <= MAX_COLUMNS &&
      parsed.data.every((row) => row.length === columns);
    return simple ? parsed.data : undefined;
  }, [text]);
  if (!rows) return fallback;
  const [head = [], ...body] = rows.slice(0, MAX_ROWS);
  return (
    <div className="markdown h-full overflow-auto p-3 text-sm">
      <table>
        <thead>
          <tr>
            {head.map((cell, column) => (
              <th key={column} className="text-left">
                {cell}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {body.map((row, index) => (
            <tr key={index}>
              {row.map((cell, column) => (
                <td key={column}>{cell}</td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
      {rows.length > MAX_ROWS && (
        <p className="text-muted-foreground">Seules les {MAX_ROWS} premières lignes sont montrées.</p>
      )}
    </div>
  );
}
