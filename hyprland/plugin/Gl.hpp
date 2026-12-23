#pragma once
#include <GLES3/gl32.h>
#include <stdexcept>
#include <string>

namespace Gl {
    inline const unsigned char VERTEX[] = {
#embed "../../prototype/glass_gpu/screen.vert"
    };

    // Hyprland remembers the GL state it set, so everything touched here goes back to what it was.
    class StateGuard {
      public:
        StateGuard() {
            glGetIntegerv(GL_CURRENT_PROGRAM, &m_program);
            glGetIntegerv(GL_VERTEX_ARRAY_BINDING, &m_vao);
            glGetIntegerv(GL_DRAW_FRAMEBUFFER_BINDING, &m_draw);
            glGetIntegerv(GL_READ_FRAMEBUFFER_BINDING, &m_read);
            glGetIntegerv(GL_VIEWPORT, m_viewport);
            glGetIntegerv(GL_SCISSOR_BOX, m_scissor);
            glGetIntegerv(GL_ACTIVE_TEXTURE, &m_active);
            glGetIntegerv(GL_BLEND_SRC_RGB, &m_blend[0]);
            glGetIntegerv(GL_BLEND_DST_RGB, &m_blend[1]);
            glGetIntegerv(GL_BLEND_SRC_ALPHA, &m_blend[2]);
            glGetIntegerv(GL_BLEND_DST_ALPHA, &m_blend[3]);
            glGetBooleanv(GL_COLOR_WRITEMASK, m_mask);
            for (int i = 0; i < STORES; i++) {
                glGetIntegerv(STORE[i], &m_stores[i]);
                glPixelStorei(STORE[i], STORE[i] == GL_UNPACK_ALIGNMENT ? 4 : 0);
            }
            glGetIntegerv(GL_PIXEL_UNPACK_BUFFER_BINDING, &m_unpack);
            glBindBuffer(GL_PIXEL_UNPACK_BUFFER, 0);
            for (int i = 0; i < 4; i++) {
                glActiveTexture(GL_TEXTURE0 + i);
                glGetIntegerv(GL_TEXTURE_BINDING_2D, &m_textures[i]);
                glGetIntegerv(GL_SAMPLER_BINDING, &m_samplers[i]);
                glBindSampler(i, 0);
            }
            for (int i = 0; i < CAPS; i++) {
                m_enabled[i] = glIsEnabled(CAP[i]);
                glDisable(CAP[i]);
            }
            glColorMask(GL_TRUE, GL_TRUE, GL_TRUE, GL_TRUE);
        }
        ~StateGuard() {
            for (int i = 0; i < CAPS; i++)
                m_enabled[i] ? glEnable(CAP[i]) : glDisable(CAP[i]);
            for (int i = 0; i < 4; i++) {
                glActiveTexture(GL_TEXTURE0 + i);
                glBindTexture(GL_TEXTURE_2D, m_textures[i]);
                glBindSampler(i, m_samplers[i]);
            }
            for (int i = 0; i < STORES; i++)
                glPixelStorei(STORE[i], m_stores[i]);
            glBindBuffer(GL_PIXEL_UNPACK_BUFFER, m_unpack);
            glActiveTexture(m_active);
            glColorMask(m_mask[0], m_mask[1], m_mask[2], m_mask[3]);
            glBlendFuncSeparate(m_blend[0], m_blend[1], m_blend[2], m_blend[3]);
            glScissor(m_scissor[0], m_scissor[1], m_scissor[2], m_scissor[3]);
            glViewport(m_viewport[0], m_viewport[1], m_viewport[2], m_viewport[3]);
            glBindFramebuffer(GL_DRAW_FRAMEBUFFER, m_draw);
            glBindFramebuffer(GL_READ_FRAMEBUFFER, m_read);
            glBindVertexArray(m_vao);
            glUseProgram(m_program);
        }
        GLint drawFramebuffer() const { return m_draw; }
        const GLint* viewport() const { return m_viewport; }

      private:
        static constexpr int    CAPS      = 6;
        static constexpr GLenum CAP[CAPS] = {GL_BLEND, GL_SCISSOR_TEST, GL_STENCIL_TEST, GL_DEPTH_TEST, GL_CULL_FACE, GL_DITHER};
        GLint                   m_program, m_vao, m_draw, m_read, m_viewport[4], m_scissor[4], m_active, m_blend[4], m_textures[4], m_samplers[4];
        static constexpr int    STORES        = 4;
        static constexpr GLenum STORE[STORES] = {GL_UNPACK_ALIGNMENT, GL_UNPACK_ROW_LENGTH, GL_UNPACK_SKIP_ROWS, GL_UNPACK_SKIP_PIXELS};
        GLint                   m_stores[STORES], m_unpack;
        GLboolean               m_mask[4], m_enabled[CAPS];
    };

    // One triangle over the whole viewport, with the vertex shader above.
    inline void triangle() { glDrawArrays(GL_TRIANGLES, 0, 3); }

    inline GLuint compile(const char* fragment, int length) {
        const GLuint  program   = glCreateProgram();
        const char*   sources[] = {(const char*)VERTEX, fragment};
        const GLint   lengths[] = {sizeof(VERTEX), length};
        const GLenum  types[]   = {GL_VERTEX_SHADER, GL_FRAGMENT_SHADER};
        GLint         ok        = 0;
        char          log[2048] = "";
        for (int i = 0; i < 2; i++) {
            const GLuint shader = glCreateShader(types[i]);
            glShaderSource(shader, 1, &sources[i], &lengths[i]);
            glCompileShader(shader);
            glGetShaderiv(shader, GL_COMPILE_STATUS, &ok);
            if (!ok)
                glGetShaderInfoLog(shader, sizeof(log), nullptr, log);
            glAttachShader(program, shader);
            glDeleteShader(shader);
            if (!ok) {
                glDeleteProgram(program);
                throw std::runtime_error(std::string("shader: ") + log);
            }
        }
        glLinkProgram(program);
        glGetProgramiv(program, GL_LINK_STATUS, &ok);
        if (!ok) {
            glDeleteProgram(program);
            throw std::runtime_error("shader program does not link");
        }
        return program;
    }
}
