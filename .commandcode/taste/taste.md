# Taste

- Prefers CLI tools installed globally so they can be invoked by bare command name from any directory, rather than run via project paths or build-tool wrappers (e.g. `resource-hogs` directly instead of `cargo run`). Confidence: 0.75
- Communicates in short, lowercase, punctuation-light one-liners (e.g. "example usecase") and expects the work to just be done end-to-end without clarifying questions. Confidence: 0.7
- Learns concepts through concrete, realistic use cases backed by runnable code snippets rather than abstract definitions alone; asks for an example right after a high-level explanation. Confidence: 0.55
- Drills below the architecture decision into the concrete primitive/API call, weighing purpose-built operations against hand-rolled client code (e.g. "is HINCRBY better then manually + 1 in code?"); wants the atomicity/round-trip tradeoff explained. Confidence: 0.5
- Frames technology decisions as explicit head-to-head comparisons grounded in real workload numbers (throughput, growth rate, latency, ops cost) and wants a definite recommendation plus the conditions that would flip it, not a fence-sitting "it depends". Confidence: 0.55
