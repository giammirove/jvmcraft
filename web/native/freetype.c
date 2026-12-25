// FreeType, for the fonts of resource packs. A face of Java's is a struct as on x86-64, with what is read of it.
#include "web.h"
#include <stdlib.h>
#include <stddef.h>
#include <ft2build.h>
#include FT_FREETYPE_H
#include FT_FONT_FORMATS_H

typedef struct { int64_t x, y; } Vector;
typedef struct { uint32_t rows, width; int32_t pitch; Address buffer; uint16_t num_grays; uint8_t pixel_mode, palette_mode; Address palette; } Bitmap;
/// FT_GlyphSlotRec
typedef struct {
    Address library, face, next; uint32_t glyph_index; Address generic[2];
    int64_t metrics[8], linear_advance[2]; Vector advance; uint32_t format; Bitmap bitmap; int32_t bitmap_left, bitmap_top;
} Slot;
/// FT_FaceRec
typedef struct {
    int64_t num_faces, face_index, face_flags, style_flags, num_glyphs; Address family_name, style_name;
    int32_t num_fixed_sizes; Address available_sizes; int32_t num_charmaps; Address charmaps, generic[2]; int64_t bbox[4];
    uint16_t units_per_em; int16_t ascender, descender, height, max_advance_width, max_advance_height, underline_position, underline_thickness;
    Address glyph, size, charmap;
    // Ours.
    FT_Face face; Slot slot;
} Face;
_Static_assert(offsetof(Face, glyph) == 152, "as on x86-64");
_Static_assert(offsetof(Slot, advance) == 128 && offsetof(Slot, bitmap) == 152 && offsetof(Slot, bitmap_left) == 192, "as on x86-64");

#define FACE(address) (AT(Face, address)->face)

FOR_JAVA(int, FT_Init_FreeType)(Address library) {
    FT_Library made = NULL;
    int error = FT_Init_FreeType(&made);
    *AT(Address, library) = ADDRESS(made);
    return error;
}
FOR_JAVA(int, FT_Done_FreeType)(Address library) { return FT_Done_FreeType(AT(void, library)); }
FOR_JAVA(int, FT_Done_Library)(Address library) { return FT_Done_FreeType(AT(void, library)); }
FOR_JAVA(int, FT_New_Memory_Face)(Address library, Address data, int64_t size, int64_t index, Address result) {
    FT_Face face;
    int error = FT_New_Memory_Face(AT(void, library), AT(FT_Byte, data), size, index, &face);
    if (error) return error;
    Face* made = calloc(1, sizeof *made);
    made->face = face;
    made->num_faces = face->num_faces, made->face_index = face->face_index, made->face_flags = face->face_flags;
    made->style_flags = face->style_flags, made->num_glyphs = face->num_glyphs;
    made->family_name = ADDRESS(face->family_name), made->style_name = ADDRESS(face->style_name);
    made->units_per_em = face->units_per_EM, made->ascender = face->ascender, made->descender = face->descender, made->height = face->height;
    made->glyph = ADDRESS(&made->slot);
    *AT(Address, result) = ADDRESS(made);
    return 0;
}
FOR_JAVA(int, FT_Done_Face)(Address face) {
    int error = FT_Done_Face(FACE(face));
    free(AT(Face, face));
    return error;
}
FOR_JAVA(int, FT_Load_Glyph)(Address address, int index, int flags) {
    Face* to = AT(Face, address);
    int error = FT_Load_Glyph(to->face, index, flags);
    if (error) return error;
    FT_GlyphSlot from = to->face->glyph;
    to->slot.glyph_index = from->glyph_index, to->slot.format = from->format;
    to->slot.advance = (Vector){ from->advance.x, from->advance.y };
    FT_Bitmap* b = &from->bitmap;
    to->slot.bitmap = (Bitmap){ b->rows, b->width, b->pitch, ADDRESS(b->buffer), b->num_grays, b->pixel_mode, b->palette_mode, 0 };
    to->slot.bitmap_left = from->bitmap_left, to->slot.bitmap_top = from->bitmap_top;
    return 0;
}
FOR_JAVA(int, FT_Select_Charmap)(Address face, int encoding) { return FT_Select_Charmap(FACE(face), encoding); }
FOR_JAVA(int, FT_Set_Pixel_Sizes)(Address face, int width, int height) { return FT_Set_Pixel_Sizes(FACE(face), width, height); }
FOR_JAVA(void, FT_Set_Transform)(Address face, Address matrix, Address delta) {
    FT_Matrix m;
    FT_Vector d;
    if (matrix) { int64_t* from = AT(int64_t, matrix); m = (FT_Matrix){ from[0], from[1], from[2], from[3] }; }
    if (delta) { int64_t* from = AT(int64_t, delta); d = (FT_Vector){ from[0], from[1] }; }
    FT_Set_Transform(FACE(face), matrix ? &m : NULL, delta ? &d : NULL);
}
FOR_JAVA(int64_t, FT_Get_First_Char)(Address face, Address glyph) { return FT_Get_First_Char(FACE(face), AT(FT_UInt, glyph)); }
FOR_JAVA(int64_t, FT_Get_Next_Char)(Address face, int64_t character, Address glyph) { return FT_Get_Next_Char(FACE(face), character, AT(FT_UInt, glyph)); }
FOR_JAVA(int, FT_Get_Char_Index)(Address face, int64_t character) { return FT_Get_Char_Index(FACE(face), character); }
FOR_JAVA(Address, FT_Get_Font_Format)(Address face) { return ADDRESS(FT_Get_Font_Format(FACE(face))); }
FOR_JAVA(Address, FT_Error_String)(int error) { return ADDRESS(FT_Error_String(error)); }
