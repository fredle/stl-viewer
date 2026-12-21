# Third-party notices

## ufbx (FBX reading)

3D Viewer reads `.fbx` files with ufbx, a C library by Samuli Raivio
(bqqbarbhg), used through the `ufbx` Rust bindings crate (0.11.8, which
bundles ufbx 0.25). ufbx is available under the MIT licence (the Rust crate is
"MIT OR Unlicense"; we use it under MIT). https://github.com/ufbx/ufbx

```
MIT License

Copyright (c) Samuli Raivio

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

Everything else the app links to is listed in `Cargo.lock`; each crate's
licence (MIT, Apache-2.0 or similar permissive terms) is in its own package.
