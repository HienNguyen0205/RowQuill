import { CARD_WIDTH, COLUMN_HEIGHT, diagramGraph, diagramRasterSize, shownColumns } from './diagramLayout';

type Graph = ReturnType<typeof diagramGraph>;

export function diagramExportGraph(graph: Graph) {
  return {
    width: graph.width,
    height: graph.height,
    cards: graph.cards.map(card => {
      const columns = shownColumns(card).map(column => ({ name: column.name, dataType: column.dataType, primary: card.relation.primaryKey.includes(column.name) }));
      return { x: card.position.x, y: card.position.y, height: card.height, name: card.relation.object.name, kind: card.relation.object.kind, columns, extra: card.position.collapsed ? 0 : card.relation.columns.length - columns.length };
    }),
    edges: graph.edges.map(({ x1, y1, bend1, bend2, x2, y2, label }) => ({ x1, y1, bend1, bend2, x2, y2, label })),
  };
}

export type DiagramImage = { format: 'svg'; graph: ReturnType<typeof diagramExportGraph> } | { format: 'png'; bytes: number[] };

export async function rasterizeDiagram(graph: ReturnType<typeof diagramExportGraph>) {
  const canvas = document.createElement('canvas');
  const size = diagramRasterSize(graph.width, graph.height);
  canvas.width = size.width;
  canvas.height = size.height;
  const context = canvas.getContext('2d');
  if (!context) throw new Error('RowQuill could not export the diagram image.');
  context.scale(size.width / graph.width, size.height / graph.height);
  context.fillStyle = '#f6f8fb';
  context.fillRect(0, 0, graph.width, graph.height);
  context.strokeStyle = '#7084a0';
  context.lineWidth = 1.5;
  for (const { x1, y1, bend1, bend2, x2, y2 } of graph.edges) {
    const back = x2 + (bend2 >= x2 ? 7 : -7);
    context.beginPath();
    context.moveTo(x1, y1);
    context.bezierCurveTo(bend1, y1, bend2, y2, x2, y2);
    context.moveTo(back, y2 - 4);
    context.lineTo(x2, y2);
    context.lineTo(back, y2 + 4);
    context.stroke();
  }
  function label(text: string, x: number, y: number, max: number) {
    let display = text.replace(/[\r\n\t]/g, ' ');
    if (context!.measureText(display).width > max) {
      const chars = Array.from(display);
      // Measure a bounded prefix. Catalog types can include long enum declarations.
      let low = 0, high = Math.min(chars.length, 150);
      while (low < high) {
        const middle = Math.ceil((low + high) / 2);
        if (context!.measureText(`${chars.slice(0, middle).join('')}…`).width <= max) low = middle;
        else high = middle - 1;
      }
      display = `${chars.slice(0, low).join('')}…`;
    }
    context!.fillText(display, x, y);
  }
  for (const { x, y, height, name, kind, columns, extra } of graph.cards) {
    context.fillStyle = '#fff';
    context.strokeStyle = '#a8b7ca';
    context.lineWidth = 1;
    context.beginPath();
    context.roundRect(x, y, CARD_WIDTH, height, 9);
    context.fill();
    context.stroke();
    context.beginPath();
    context.moveTo(x, y + 39);
    context.lineTo(x + CARD_WIDTH, y + 39);
    context.stroke();
    context.fillStyle = '#122139';
    context.font = 'bold 14px sans-serif';
    context.textAlign = 'left';
    label(name, x + 12, y + 24, 162);
    context.font = '12px sans-serif';
    context.textAlign = 'right';
    context.fillStyle = '#506178';
    label(kind, x + 215, y + 24, 38);
    for (const [index, column] of columns.entries()) {
      const baseline = y + 60 + index * COLUMN_HEIGHT;
      context.textAlign = 'left';
      context.fillStyle = '#122139';
      label(`${column.primary ? 'PK ' : ''}${column.name}`, x + 12, baseline, 110);
      context.textAlign = 'right';
      context.fillStyle = '#506178';
      label(column.dataType, x + 215, baseline, 85);
    }
    if (extra > 0) {
      context.textAlign = 'left';
      label(`+${extra}`, x + 12, y + height - 8, 80);
    }
  }
  const blob = await new Promise<Blob>((resolve, reject) => canvas.toBlob(value => value ? resolve(value) : reject(new Error('RowQuill could not export the diagram image.')), 'image/png'));
  return Array.from(new Uint8Array(await blob.arrayBuffer()));
}
