#import "AngleSurface.h"

#import <EGL/egl.h>
#import <EGL/eglext.h>
#import <EGL/eglext_angle.h>
#include <stdio.h>
#include <string.h>

@implementation AngleSurface {
  CAMetalLayer *_layer;
  EGLDisplay _display;
  EGLConfig _config;
  EGLContext _context;
  BOOL _es2;
  EGLSurface _surface;
  char _problem[64];
}

- (instancetype)initWithLayer:(CAMetalLayer *)layer {
  self = [super init];
  _layer = layer;
  return self;
}

- (const char *)failed:(const char *)what {
  snprintf(_problem, sizeof _problem, "%s: %#x", what, eglGetError());
  return _problem;
}

- (const char *)attach {
  if (!_context) {
    const EGLAttrib metal[] = {EGL_PLATFORM_ANGLE_TYPE_ANGLE, EGL_PLATFORM_ANGLE_TYPE_METAL_ANGLE, EGL_NONE};
    _display = eglGetPlatformDisplay(EGL_PLATFORM_ANGLE_ANGLE, NULL, metal);
    if (!eglInitialize(_display, NULL, NULL)) return [self failed:"no display"];
    const EGLint wanted[] = {EGL_RED_SIZE, 8, EGL_GREEN_SIZE, 8, EGL_BLUE_SIZE, 8, EGL_ALPHA_SIZE, 8,
                             EGL_RENDERABLE_TYPE, EGL_OPENGL_ES2_BIT, EGL_SURFACE_TYPE, EGL_WINDOW_BIT, EGL_NONE};
    EGLint count = 0;
    if (!eglChooseConfig(_display, wanted, &_config, 1, &count) || !count) return [self failed:"no config"];
    // GPUs before the A11 have OpenGL ES 2 alone.
    for (EGLint version = 3; version >= 2 && !_context; version--) {
      const EGLint asked[] = {EGL_CONTEXT_CLIENT_VERSION, version, EGL_NONE};
      _context = eglCreateContext(_display, _config, EGL_NO_CONTEXT, asked);
      if (_context) _es2 = version == 2;
    }
    if (!_context) return [self failed:"no context"];
  }
  _surface = eglCreateWindowSurface(_display, _config, (__bridge EGLNativeWindowType)_layer, NULL);
  if (!_surface) return [self failed:"no surface"];
  if (!eglMakeCurrent(_display, _surface, _surface, _context)) return [self failed:"not current"];
  return NULL;
}

- (void)detach {
  if (!_surface) return;
  eglMakeCurrent(_display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
  eglDestroySurface(_display, _surface);
  _surface = EGL_NO_SURFACE;
}

- (void)swap {
  eglSwapBuffers(_display, _surface);
}

- (const void *)functionNamed:(const char *)name {
  // ANGLE exposes the ES 3 entry points even on ES 2, where only the OES ones work.
  if (_es2) {
    if (!strcmp(name, "glGenVertexArrays")) name = "glGenVertexArraysOES";
    else if (!strcmp(name, "glBindVertexArray")) name = "glBindVertexArrayOES";
    else if (!strcmp(name, "glDeleteVertexArrays")) name = "glDeleteVertexArraysOES";
    else if (!strcmp(name, "glIsVertexArray")) name = "glIsVertexArrayOES";
  }
  return (const void *)eglGetProcAddress(name);
}

@end
