import { useEffect, useRef } from "react";
import { Network } from "vis-network";
import { DataSet } from "vis-data";
import { VisGraph } from "../api";

export function KnowledgeGraphView({ graph }: { graph: VisGraph }) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!ref.current) return;
    const nodes = new DataSet(graph.nodes.map((n) => ({ id: n.id, label: n.label, group: n.group as any, title: n.title })));
    const edges = new DataSet(graph.edges.map((e, i) => ({ id: i, from: e.from, to: e.to, title: e.title, label: e.label })));
    const network = new Network(ref.current, { nodes: nodes as any, edges: edges as any }, {
      nodes: { shape: "dot", size: 14, font: { color: "#e0e0e0", size: 13 }, borderWidth: 1 },
      edges: { arrows: graph.directed ? "to" : "", color: { color: "#555", highlight: "#7c5cff", hover: "#888" }, smooth: { enabled: true, type: "continuous", roundness: 0.5 }, font: { size: 0, color: "#888" } },
      physics: { barnesHut: { gravitationalConstant: -9000, springLength: 130, springConstant: 0.03 }, stabilization: { iterations: 250 }, minVelocity: 0.5 },
      interaction: { hover: true, zoomView: true, dragView: true, dragNodes: true, navigationButtons: true, keyboard: true, tooltipDelay: 120 },
    });
    network.on("zoom", (p) => { edges.forEach((e: any) => edges.update({ id: e.id, font: { size: p.scale > 1.3 ? 9 : 0 } } as any)); });
    return () => network.destroy();
  }, [graph]);

  return (
    <div className="relative h-full w-full">
      <div ref={ref} className="h-full w-full" />
      <div className="absolute bottom-2 left-3 text-[11px] text-white/40">
        {graph.truncated ? `showing top ${graph.shown_nodes} of ${graph.total_nodes} nodes (most connected)` : `${graph.shown_nodes} nodes`} · scroll to zoom · drag to pan
      </div>
    </div>
  );
}
