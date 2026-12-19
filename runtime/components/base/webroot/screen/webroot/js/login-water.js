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
        doc.body.insertBefore(canvas, doc.body.firstChild);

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
            uniform float uRippleGain;
            uniform float uCalm;
            uniform vec4 uRipples[16];

            float caustic(vec2 uv) {
                float t = uTime * 0.4 + 23.0;
                vec2 p = mod(uv * 6.2831853, 6.2831853) - 250.0;
                vec2 i = p;
                float c = 1.0;
                const float inten = 0.005;
                for (int n = 0; n < 5; n++) {
                    float tt = t * (1.0 - (3.5 / float(n + 1)));
                    i = p + vec2(cos(tt - i.x) + sin(tt + i.y), sin(tt - i.y) + cos(tt + i.x));
                    c += 1.0 / length(vec2(
                        p.x / (sin(i.x + tt) / inten),
                        p.y / (cos(i.y + tt) / inten)
                    ));
                }
                c /= 5.0;
                c = 1.17 - pow(c, 1.4);
                return pow(abs(c), 8.0);
            }

            void main() {
                vec2 uv = gl_FragCoord.xy / uResolution;
                uv.x *= uResolution.x / uResolution.y;
                vec2 p = (gl_FragCoord.xy - 0.5 * uResolution) / uResolution.y;

                for (int n = 0; n < 16; n++) {
                    vec4 rp = uRipples[n];
                    if (rp.w < 0.5) continue;
                    float age = uTime - rp.z;
                    if (age < 0.0 || age > 4.2) continue;
                    vec2 delta = p - rp.xy;
                    float dist = length(delta);
                    float wave = sin(dist * 24.0 - age * 8.0) * exp(-dist * 3.5) * exp(-age * 1.6);
                    uv += normalize(delta + vec2(0.0001)) * wave * 0.4 * uRippleGain;
                }

                float light = caustic(uv * 1.6) * mix(0.6, 1.0, uCalm);
                vec3 deep = vec3(0.02, 0.10, 0.17);
                vec3 shallow = vec3(0.05, 0.34, 0.42);
                vec3 color = mix(deep, shallow, smoothstep(1.0, -0.3, length(p)));
                color += vec3(0.35, 0.85, 0.80) * light;
                color += vec3(0.85, 1.0, 0.95) * pow(light, 1.8) * 0.5;
                color *= 0.6 + 0.6 * smoothstep(1.35, 0.1, length(p));
                color = color / (color + 0.75);
                float grain = fract(sin(dot(gl_FragCoord.xy, vec2(12.9, 78.2))) * 43758.5) - 0.5;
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
        const uRippleGain = gl.getUniformLocation(program, "uRippleGain");
        const uCalm = gl.getUniformLocation(program, "uCalm");
        const uRipples = gl.getUniformLocation(program, "uRipples[0]");

        const ripples = new Float32Array(MAX_RIPPLES * 4);
        let head = 0;
        let clock = 0;
        let lastStamp = root.performance.now();
        let lastDrop = null;
        const motionQuery = root.matchMedia("(prefers-reduced-motion: reduce)");

        function motionScale() { return motionQuery.matches ? 0.28 : 1; }

        function resize() {
            const dpr = Math.min(root.devicePixelRatio || 1, 2);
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
            if (canvas.setPointerCapture) canvas.setPointerCapture(event.pointerId);
            spawn(toPlane(event.clientX, event.clientY));
        });
        canvas.addEventListener("pointermove", (event) => {
            if (event.buttons === 0) return;
            dropIfFar(toPlane(event.clientX, event.clientY));
        });
        root.addEventListener("resize", resize);
        resize();

        gl.useProgram(program);
        gl.enableVertexAttribArray(0);
        gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);

        function frame(now) {
            const dt = Math.min(0.05, (now - lastStamp) / 1000);
            lastStamp = now;
            clock += dt * motionScale();
            resize();
            gl.uniform2f(uResolution, canvas.width, canvas.height);
            gl.uniform1f(uTime, clock);
            gl.uniform1f(uRippleGain, motionQuery.matches ? 0.35 : 1);
            gl.uniform1f(uCalm, motionQuery.matches ? 0.45 : 1);
            gl.uniform4fv(uRipples, ripples);
            gl.drawArrays(gl.TRIANGLES, 0, 3);
            root.requestAnimationFrame(frame);
        }
        root.requestAnimationFrame(frame);
    }

    if (root.document) {
        if (root.document.readyState === "loading") root.document.addEventListener("DOMContentLoaded", start, { once: true });
        else start();
    }
})(typeof window !== "undefined" ? window : globalThis);
