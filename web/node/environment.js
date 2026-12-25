// The program sees the environment of Node, which Emscripten hides.
Module.preRun = [() => { Object.assign(ENV, process.env); }];
