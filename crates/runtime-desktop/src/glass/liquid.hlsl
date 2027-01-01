cbuffer Room : register(b0)
{
   float4 window;
   float4 picture;
   float4 look;
   float4 ground;
   float4 places[24];
   float4 kinds[24];
   float4 tints[24];
};

Texture2D<float4> wallpaper : register(t0);
SamplerState soft : register(s0);

float4 cover(uint corner : SV_VertexID) : SV_Position
{
   float2 at = float2((corner << 1) & 2, corner & 2);
   return float4(at * float2(2, -2) + float2(-1, 1), 0, 1);
}

float outside(float2 at, float2 half_size, float round)
{
   float2 past = abs(at) - half_size + round;
   return length(max(past, 0)) + min(max(past.x, past.y), 0) - round;
}

float3 behind(float2 at, float blur)
{
   float2 uv = (at - picture.xy) / picture.zw;
   bool is_sharp = blur < 0.8;
   int taps = is_sharp ? 1 : 16;
   float level = is_sharp ? 0 : max(log2(blur * window.w * 0.55), 0);
   float3 sum = 0;
   [loop] for (int tap = 0; tap < taps; tap++)
   {
      float turn = (tap + 0.5) * 2.399963;
      float far = is_sharp ? 0 : sqrt((tap + 0.5) / 16) * blur;
      sum += wallpaper.SampleLevel(soft, uv + float2(cos(turn), sin(turn)) * far / picture.zw, level).rgb;
   }
   return sum / taps;
}

float3 readable(float3 color, float knee, float slope)
{
   float gray = dot(color, float3(0.3, 0.59, 0.11));
   return color * (min(gray, knee + max(gray - knee, 0) * slope) / max(gray, 0.001));
}

float4 paint(float4 position : SV_Position) : SV_Target
{
   float2 at = position.xy;
   bool is_clear = ground.z > 0;
   float scale = max(look.w, 0.5);
   float top = 1 - smoothstep(22 * scale, 56 * scale, at.y);
   float4 color = float4(0, 0, 0, 0.42 * top);
   [branch] if (!is_clear)
   {
      float3 seen = behind(at, ground.y) * (1 - ground.x);
      color = float4(lerp(seen, readable(seen, 0.3, 0.2), top), 1);
   }
   int count = (int)window.z;
   [loop] for (int pane = 0; pane < count; pane++)
   {
      float2 half_size = places[pane].zw * 0.5;
      float2 from_middle = at - places[pane].xy - half_size;
      float round = kinds[pane].x;
      float edge = outside(from_middle, half_size, round);
      [branch] if (edge > 0)
      {
         float fall = max(outside(from_middle - float2(0, 8 * scale), half_size, round), 0);
         float dark = kinds[pane].w * exp(-fall / (16 * scale));
         color = float4(color.rgb * (1 - dark), 1 - (1 - color.a) * (1 - dark));
      }
      [branch] if (edge < 1)
      {
         float2 step = float2(0.75, 0);
         float2 normal = normalize(float2(
            outside(from_middle + step.xy, half_size, round) - outside(from_middle - step.xy, half_size, round),
            outside(from_middle + step.yx, half_size, round) - outside(from_middle - step.yx, half_size, round)) + 1e-5);
         float bevel = min(min(half_size.x, half_size.y), max(round * 0.95, 8 * scale));
         float rise = 1 - saturate(-edge / bevel);
         float steep = min(rise * rise * rise / sqrt(max(1 - rise * rise, 0.035)), 3.4);
         float bend = steep * bevel * 0.62 * look.x * kinds[pane].z;
         float blur = kinds[pane].y;
         float3 glass;
         [branch] if (is_clear)
         {
            glass = 0;
         }
         else if (bend > 0.75)
         {
            glass.r = behind(at - normal * bend * 1.10, blur).r;
            glass.g = behind(at - normal * bend, blur).g;
            glass.b = behind(at - normal * bend * 0.90, blur).b;
         }
         else
         {
            glass = behind(at, blur);
         }
         float gray = dot(glass, float3(0.3, 0.59, 0.11));
         glass = is_clear ? 0 : (lerp(gray.xxx, glass, look.z) * 1.08 + 0.012) * (1 - ground.x);
         float2 curve = kinds[pane].z < 1 ? float2(0.22, 0.14) : float2(0.38, 0.25);
         glass = readable(glass, curve.x, curve.y);
         glass = lerp(glass, tints[pane].rgb, tints[pane].a);
         float solid = is_clear ? tints[pane].a : 1;
         float facing = dot(normal, float2(-0.5523, -0.8336));
         float glint = pow(max(facing, 0), 1.6) + 0.62 * pow(max(-facing, 0), 2.4);
         float rim = smoothstep(1.9 * scale, 0.35 * scale, -edge);
         float down = smoothstep(0, 1, (from_middle.y + half_size.y) / (2 * half_size.y));
         float light = look.y * (rim * (0.10 + 0.78 * glint) + exp(edge / (7 * scale)) * 0.15 * glint + 0.055 * (1 - down));
         float4 laid = float4(glass + light, 1 - (1 - solid) * (1 - saturate(light)));
         bool is_control = is_clear && kinds[pane].z < 1;
         laid += is_control ? color * (1 - laid.a) : 0;
         color = lerp(color, laid, saturate(0.5 - edge));
      }
   }
   return float4(min(saturate(color.rgb), saturate(color.a)), saturate(color.a));
}

cbuffer Ends : register(b1)
{
   float4 sheet;
   float4 spots[64];
   float4 shifts[64];
   float4 frames[64];
   float4 covers[12];
   float4 dim;
};

struct Strip
{
   float4 position : SV_Position;
   nointerpolation uint spot : SPOT;
};

Strip strip(uint corner : SV_VertexID)
{
   static const float2 corners[6] = { float2(0, 0), float2(1, 0), float2(0, 1), float2(0, 1), float2(1, 0), float2(1, 1) };
   Strip made;
   made.spot = corner / 6;
   float2 at = (spots[made.spot].xy + corners[corner % 6] * spots[made.spot].zw) / sheet.xy;
   made.position = float4(at * float2(2, -2) + float2(-1, 1), 0, 1);
   return made;
}

struct Faded
{
   float4 color : SV_Target0;
   float4 strength : SV_Target1;
};

Faded fade(Strip seen)
{
   float2 at = seen.position.xy + shifts[seen.spot].xy;
   float4 frame = frames[seen.spot];
   float2 middle = frame.zw * 0.5;
   float strength = frame.w > 0
      ? saturate(outside(at - frame.xy - middle, middle, shifts[seen.spot].z) / sheet.w + 2)
      : smoothstep(shifts[seen.spot].z, shifts[seen.spot].w, at.y);
   int count = (int)sheet.z;
   [loop] for (int cover = 0; cover < count; cover++)
   {
      float2 half_size = covers[cover].zw * 0.5;
      float far = outside(at - covers[cover].xy - half_size, half_size, 8 * sheet.w);
      strength *= saturate(far / (14 * sheet.w));
   }
   Faded made;
   made.color = wallpaper.Load(int3(at, 0)) * (1 - dim.a) + dim;
   made.strength = strength;
   return made;
}
