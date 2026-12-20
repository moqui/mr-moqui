/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * The /Login page's water. The page inserts this script; it draws a full-viewport canvas behind the sign-in card
 * (css/moqui-html.css, body.Login). A click or a drag on the water leaves a ripple. With no WebGL the canvas stays
 * clear and the style sheet's gradient shows. The form still posts with this script off.
 */
(function (root) {
    "use strict";
    const MAX_RIPPLES = 16;

    function start() {
        const doc = root.document;
        if (!doc || !doc.body || !doc.body.classList.contains("Login") || doc.getElementById("login-water")) return;
        const canvas = doc.createElement("canvas");
        canvas.id = "login-water";
        const motionQuery = root.matchMedia("(prefers-reduced-motion: reduce)");
        if (motionQuery.matches) {
            motionQuery.addEventListener("change", start, { once: true });
            return;
        }
        canvas.setAttribute("aria-hidden", "true");

        const gl = canvas.getContext("webgl", {
            alpha: false, antialias: false, depth: false, stencil: false, preserveDrawingBuffer: false
        });
        if (!gl) { doc.body.classList.add("no-gl"); return; }

        const vertSrc = `
            attribute vec2 aPos;
            void main() {
                gl_Position = vec4(aPos, 0.0, 1.0);
            }
        `;
        const fragSrc = `
            precision highp float;

            uniform vec2 uResolution;
            uniform float uTime;
            uniform vec4 uRipples[16];

            // Light collects along the crests of two crossing swells. A slower current bends both sets of crests.
            float caustic(vec2 uv) {
                float t = uTime * 0.38;
                vec2 flow = uv * 12.0;
                flow += 0.75 * vec2(sin(flow.y + t), cos(flow.x - 0.7 * t));
                float swell = sin(flow.x + 0.48 * flow.y + t) + cos(flow.y - 0.65 * flow.x - t);
                float crest = swell + 0.32 * sin(2.7 * flow.y + 1.1 * flow.x + t);
                return 0.18 * exp(-15.0 * crest * crest) + 0.045 * (swell + 2.0);
            }

            void main() {
                // gl_FragCoord is mediump, whatever the default: in 16 bits (AMD) the grain's dot product below passes
                // 65504 partway up the page, and all above that line is black
                highp vec2 frag = gl_FragCoord.xy;
                vec2 uv = frag / uResolution;
                uv.x *= uResolution.x / uResolution.y;
                vec2 p = (frag - 0.5 * uResolution) / uResolution.y;

                for (int n = 0; n < 16; n++) {
                    vec4 rp = uRipples[n];
                    if (rp.w < 0.5) continue;
                    float age = uTime - rp.z;
                    if (age < 0.0 || age > 4.2) continue;
                    vec2 delta = p - rp.xy;
                    float dist = length(delta);
                    float wave = sin(dist * 24.0 - age * 8.0) * exp(-dist * 3.5) * exp(-age * 1.6);
                    uv += normalize(delta + vec2(0.0001)) * wave * 0.4;
                }

                float light = caustic(uv * 1.6);
                vec3 deep = vec3(0.02, 0.10, 0.17);
                vec3 shallow = vec3(0.04, 0.19, 0.36);
                vec3 color = mix(deep, shallow, 1.0 - smoothstep(-0.3, 1.0, length(p)));
                color += vec3(0.28, 0.60, 0.92) * light;
                color += vec3(0.85, 1.0, 0.95) * pow(light, 1.8) * 0.5;
                color *= 1.2 - 0.6 * smoothstep(0.1, 1.35, length(p));
                color = color / (color + 0.75);
                float grain = fract(sin(dot(frag, vec2(12.9, 78.2))) * 43758.5) - 0.5;
                color += grain * 0.025;
                color = pow(max(color, 0.0), vec3(0.85));
                gl_FragColor = vec4(color, 1.0);
            }
        `;

        function compile(type, source) {
            const shader = gl.createShader(type);
            gl.shaderSource(shader, source);
            gl.compileShader(shader);
            if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
                gl.deleteShader(shader);
                return null;
            }
            return shader;
        }

        const vs = compile(gl.VERTEX_SHADER, vertSrc);
        const fs = compile(gl.FRAGMENT_SHADER, fragSrc);
        const program = vs && fs ? gl.createProgram() : null;
        if (program) {
            gl.attachShader(program, vs);
            gl.attachShader(program, fs);
            gl.bindAttribLocation(program, 0, "aPos");
            gl.linkProgram(program);
        }
        if (!program || !gl.getProgramParameter(program, gl.LINK_STATUS)) {
            doc.body.classList.add("no-gl");
            return;
        }

        const buffer = gl.createBuffer();
        gl.bindBuffer(gl.ARRAY_BUFFER, buffer);
        gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);

        const uResolution = gl.getUniformLocation(program, "uResolution");
        const uTime = gl.getUniformLocation(program, "uTime");
        const uRipples = gl.getUniformLocation(program, "uRipples[0]");

        const ripples = new Float32Array(MAX_RIPPLES * 4);
        let head = 0;
        let clock = 0;
        let lastStamp = root.performance.now();
        let lastDrop = null;
        let animation;
        function stop() {
            root.cancelAnimationFrame(animation);
            canvas.remove();
            motionQuery.removeEventListener("change", stop);
            if (motionQuery.matches) motionQuery.addEventListener("change", start, { once: true });
        }
        motionQuery.addEventListener("change", stop);
        canvas.addEventListener("webglcontextlost", stop, { once: true });

        function resize() {
            const dpr = Math.min(root.devicePixelRatio || 1, 1.5, 1600 / Math.max(root.innerWidth, root.innerHeight));
            const w = Math.max(1, Math.floor(root.innerWidth * dpr));
            const h = Math.max(1, Math.floor(root.innerHeight * dpr));
            if (canvas.width !== w || canvas.height !== h) {
                canvas.width = w;
                canvas.height = h;
            }
            gl.viewport(0, 0, canvas.width, canvas.height);
        }

        function toPlane(clientX, clientY) {
            const rect = canvas.getBoundingClientRect();
            const x = ((clientX - rect.left) / rect.width) * canvas.width;
            const y = (1 - (clientY - rect.top) / rect.height) * canvas.height;
            return {
                x: (x - canvas.width * 0.5) / canvas.height,
                y: (y - canvas.height * 0.5) / canvas.height
            };
        }

        function spawn(pos) {
            const i = head * 4;
            ripples[i] = pos.x;
            ripples[i + 1] = pos.y;
            ripples[i + 2] = clock;
            ripples[i + 3] = 1;
            head = (head + 1) % MAX_RIPPLES;
            lastDrop = pos;
        }

        function dropIfFar(pos) {
            if (!lastDrop) { spawn(pos); return; }
            const dx = pos.x - lastDrop.x;
            const dy = pos.y - lastDrop.y;
            if (dx * dx + dy * dy > 0.045 * 0.045) spawn(pos);
        }

        canvas.addEventListener("pointerdown", (event) => {
            spawn(toPlane(event.clientX, event.clientY));
        });
        canvas.addEventListener("pointermove", (event) => {
            if (event.buttons === 0) return;
            dropIfFar(toPlane(event.clientX, event.clientY));
        });
        doc.body.insertBefore(canvas, doc.body.firstChild);
        resize();

        gl.useProgram(program);
        gl.enableVertexAttribArray(0);
        gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);

        function frame(now) {
            const dt = Math.min(0.05, (now - lastStamp) / 1000);
            lastStamp = now;
            clock += dt;
            resize();
            gl.uniform2f(uResolution, canvas.width, canvas.height);
            gl.uniform1f(uTime, clock);
            gl.uniform4fv(uRipples, ripples);
            gl.drawArrays(gl.TRIANGLES, 0, 3);
            animation = root.requestAnimationFrame(frame);
        }
        animation = root.requestAnimationFrame(frame);
    }

    if (root.document) {
        if (root.document.readyState === "loading") root.document.addEventListener("DOMContentLoaded", start, { once: true });
        else start();
    }
})(typeof window !== "undefined" ? window : globalThis);
