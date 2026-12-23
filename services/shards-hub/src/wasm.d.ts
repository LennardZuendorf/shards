declare module '*.wasm' {
  const module: WebAssembly.Module;
  export default module;
}

/** JavaScript Promise Integration, which the Workers types do not declare yet. */
declare namespace WebAssembly {
  class Suspending {
    constructor(imported: (...args: any[]) => unknown);
  }
  function promising(exported: unknown): () => Promise<unknown>;
}
