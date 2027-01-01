//! The face that the T-Dongle's screen shows: a sun, whose server it is, and how that is. It is
//! drawn here with nothing of the board, so that a computer can draw the same: `on_a_computer.rs`.

use crate::code::Modules;

/// How wide the picture is, in pixels.
pub const WIDTH: i32 = 160;
/// How high.
pub const HEIGHT: i32 = 80;

/// How the sun looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mood {
    /// Eyes open, and a smile.
    Awake,
    /// Eyes half closed.
    Thrifty,
    /// It yawns.
    WindingDown,
    /// Eyes closed.
    Asleep,
    /// One eye open.
    Waking,
    /// A grin, with sparks.
    Posted,
    /// It worries.
    Trouble,
}

/// What a picture is made from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Look {
    /// How the sun looks.
    pub mood: Mood,
    /// Whose server it is. Nothing is shown if this is empty.
    pub name: String,
    /// How the server is, or what is wrong.
    pub words: String,
    /// How full the battery is, in percent, if that is known.
    pub battery: Option<u8>,
}

/// A colour as the display takes it: five bits of red, six of green and five of blue.
type Colour = u16;

const fn colour(red: u16, green: u16, blue: u16) -> Colour {
    (red >> 3) << 11 | (green >> 2) << 5 | blue >> 3
}

// As on the server's pages.
const YELLOW: Colour = colour(0xff, 0xd2, 0x1f);
const INK: Colour = colour(0x14, 0x14, 0x14);
const PAPER: Colour = colour(0xf2, 0xf0, 0xe9);

/// The picture: two bytes a pixel, row by row from the top left, the one with the red first, as
/// the display takes them.
pub struct Picture {
    bytes: Vec<u8>,
    /// Whether something was to be drawn beside it.
    pub beside: bool,
}

/// Whether a point is in something that is drawn. Points and lengths are in eighths of a pixel.
type Place = (i32, i32);

impl Picture {
    /// One with nothing on it.
    fn blank() -> Picture {
        Picture {
            bytes: INK
                .to_be_bytes()
                .repeat(usize::try_from(WIDTH * HEIGHT).unwrap_or_default()),
            beside: false,
        }
    }

    /// The pixels, as they go to the display.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Mixes so many sixteenths of a colour into a pixel.
    fn put(&mut self, x: i32, y: i32, colour: Colour, sixteenths: i32) {
        if !(0..WIDTH).contains(&x) || !(0..HEIGHT).contains(&y) {
            self.beside = true;
            return;
        }
        let at = usize::try_from(2 * (y * WIDTH + x)).unwrap_or_default();
        let Some(pixel) = self.bytes.get_mut(at..at + 2) else {
            return;
        };
        let before = u16::from_be_bytes([pixel[0], pixel[1]]);
        let mixed = [(11, 31), (5, 63), (0, 31)].map(|(shift, most)| {
            let part = |colour: Colour| i32::from(colour >> shift & most);
            let sum = part(before) * (16 - sixteenths) + part(colour) * sixteenths;
            u16::try_from((sum + 8) / 16).unwrap_or_default() << shift
        });
        pixel.copy_from_slice(&(mixed[0] | mixed[1] | mixed[2]).to_be_bytes());
    }

    /// Fills a part so wide and so high, from its upper left corner, all in pixels.
    fn block(&mut self, (x, y): (i32, i32), (wide, high): (i32, i32), colour: Colour) {
        for y in y..y + high {
            for x in x..x + wide {
                self.put(x, y, colour, 16);
            }
        }
    }

    /// Draws what `within` says is in it, of what lies between two corners. Of each pixel 16
    /// points are looked at, so that edges are smooth.
    fn fill(&mut self, from: Place, to: Place, colour: Colour, within: impl Fn(Place) -> bool) {
        for y in from.1.div_euclid(8)..=to.1.div_euclid(8) {
            for x in from.0.div_euclid(8)..=to.0.div_euclid(8) {
                let points = (0..16)
                    .filter(|n| within((8 * x + 1 + 2 * (n % 4), 8 * y + 1 + 2 * (n / 4))))
                    .count();
                if points > 0 {
                    self.put(x, y, colour, i32::try_from(points).unwrap_or(16));
                }
            }
        }
    }

    /// An oval so wide and so high to each side of its middle, or the part of it below `top`.
    fn oval(&mut self, middle: Place, (wide, high): (i32, i32), top: i32, colour: Colour) {
        let (from, to) = (
            (middle.0 - wide, top.max(middle.1 - high)),
            (middle.0 + wide, middle.1 + high),
        );
        self.fill(from, to, colour, |(x, y)| {
            let (x, y) = ((x - middle.0) * high, (y - middle.1) * wide);
            y >= (top - middle.1) * wide
                && i64::from(x).pow(2) + i64::from(y).pow(2) <= i64::from(wide * high).pow(2)
        });
    }

    /// A line with round ends, through some points.
    fn line(&mut self, points: &[Place], width: i32, colour: Colour) {
        let edges = |of: fn(&Place) -> i32| {
            let all = points.iter().map(of);
            (
                all.clone().min().unwrap_or(0) - width / 2,
                all.max().unwrap_or(0) + width / 2,
            )
        };
        let ((left, right), (top, bottom)) = (edges(|point| point.0), edges(|point| point.1));
        self.fill((left, top), (right, bottom), colour, |point| {
            points
                .windows(2)
                .any(|ends| is_near(point, ends[0], ends[1], width))
        });
    }

    /// A line from one point to another that bends towards a third.
    fn curve(&mut self, [from, towards, to]: [Place; 3], width: i32, colour: Colour) {
        let along = |n: i32| {
            let at = |from: i32, towards: i32, to: i32| {
                ((8 - n).pow(2) * from + 2 * n * (8 - n) * towards + n * n * to) / 64
            };
            (at(from.0, towards.0, to.0), at(from.1, towards.1, to.1))
        };
        let points: [Place; 9] = std::array::from_fn(|n| along(i32::try_from(n).unwrap_or(8)));
        self.line(&points, width, colour);
    }

    /// Text with its upper left corner here, in pixels.
    fn text(&mut self, (x, y): (i32, i32), size: Size, text: &str, colour: Colour) {
        for (n, sign) in (0..).zip(text.chars()) {
            for (row, bits) in (0..).zip(drawn(sign)) {
                for column in (0..5).filter(|column| bits >> (4 - column) & 1 == 1) {
                    for part in 0..size.0 * size.1 {
                        self.put(
                            x + size.0 * (WIDE * n + column) + part % size.0,
                            y + size.1 * row + part / size.0,
                            colour,
                            16,
                        );
                    }
                }
            }
        }
    }
}

/// Where the upper left corner of a code is, in pixels, and how large each of its modules.
pub const CODE: (i32, i32) = (4, 2);
pub const MODULE: i32 = 3;

/// A code on a light ground, and beside it what is there for people to read: twice at most a word
/// for what it is, and below that in larger letters what it is, and at the bottom the same in small.
pub fn with_code(code: &Modules, said: &[(&str, &str)], last: (&str, &str)) -> Picture {
    let side = i32::try_from(code.len()).unwrap_or_default();
    let light = 2 * CODE.0 + MODULE * side;
    let mut picture = Picture::blank();
    picture.block((0, 0), (light, HEIGHT), PAPER);
    for (y, row) in (0..).zip(code) {
        for x in (0..side).filter(|x| row >> x & 1 == 1) {
            let at = (CODE.0 + MODULE * x, CODE.1 + MODULE * y);
            picture.block(at, (MODULE, MODULE), INK);
        }
    }
    let left = light + 5;
    for (top, (what, is)) in [2, 31].into_iter().zip(said) {
        picture.text((left, top), SMALL, what, YELLOW);
        picture.text((left, top + HIGH), HIGH_ONLY, is, PAPER);
    }
    picture.text((left, 60), SMALL, last.0, YELLOW);
    picture.text((left, 60 + HIGH + 1), SMALL, last.1, PAPER);
    picture
}

/// Whether a point is as near to the line between two others as half its width.
fn is_near(point: Place, from: Place, to: Place, width: i32) -> bool {
    let (along, off) = (
        (to.0 - from.0, to.1 - from.1),
        (point.0 - from.0, point.1 - from.1),
    );
    let square = |(x, y): Place| i64::from(x).pow(2) + i64::from(y).pow(2);
    let near = i64::from(width).pow(2);
    let (far, length) = (i64::from(along.0 * off.0 + along.1 * off.1), square(along));
    if far <= 0 {
        4 * square(off) <= near
    } else if far >= length {
        4 * square((point.0 - to.0, point.1 - to.1)) <= near
    } else {
        4 * i64::from(along.0 * off.1 - along.1 * off.0).pow(2) <= near * length
    }
}

/// Draws the picture.
pub fn draw(look: &Look) -> Picture {
    let mut picture = Picture::blank();
    sun(&mut picture, look.mood);
    beside_it(&mut picture, look);
    picture
}

/// Where the middle of the sun is, and how far its edge is from there.
const SUN: Place = (8 * 34, 8 * 40);
const EDGE: i32 = 8 * 20;

/// The way to each of its rays, in 256ths.
const RAYS: [Place; 12] = [
    (0, -256),
    (128, -222),
    (222, -128),
    (256, 0),
    (222, 128),
    (128, 222),
    (0, 256),
    (-128, 222),
    (-222, 128),
    (-256, 0),
    (-222, -128),
    (-128, -222),
];

/// A pixel, in the eighths that what follows is measured in.
const PX: i32 = 8;

fn sun(picture: &mut Picture, mood: Mood) {
    // How long its rays are.
    let rays = match mood {
        Mood::Awake => 7,
        Mood::Posted => 8,
        Mood::Thrifty | Mood::Trouble => 4,
        Mood::Waking => 3,
        Mood::WindingDown => 2,
        Mood::Asleep => 0,
    };
    for (x, y) in RAYS.iter().filter(|_| rays > 0) {
        let at = |far: i32| (SUN.0 + x * far / 256, SUN.1 + y * far / 256);
        let from = EDGE + 5 * PX;
        picture.line(&[at(from), at(from + (rays - 1) * PX)], 3 * PX, YELLOW);
    }
    picture.oval(SUN, (EDGE, EDGE), 0, YELLOW);

    let at = |x: i32, y: i32| (SUN.0 + x * PX / 2, SUN.1 + y * PX / 2);
    // Half pixels from the middle, to the right and down.
    let mut bend = |points: [(i32, i32); 3], width| {
        picture.curve(points.map(|(x, y)| at(x, y)), width, INK);
    };
    let (closed, thick) = (2 * PX + PX / 2, 3 * PX);
    match mood {
        Mood::Awake => bend([(-17, 11), (0, 31), (17, 11)], thick),
        Mood::Thrifty => bend([(-12, 17), (0, 23), (12, 17)], closed),
        Mood::Asleep => {
            bend([(-7, 18), (0, 23), (7, 18)], closed);
            for side in [-15, 15] {
                bend([(side - 8, -5), (side, 5), (side + 8, -5)], closed);
            }
        }
        Mood::Waking => {
            bend([(-10, 17), (0, 24), (10, 17)], closed);
            bend([(-23, -4), (-15, 5), (-7, -4)], closed);
        }
        Mood::WindingDown => {
            for side in [-16, 16] {
                bend([(side - 7, -9), (side, -17), (side + 7, -9)], closed);
            }
        }
        Mood::Posted => {
            for side in [-15, 15] {
                bend([(side - 7, -5), (side, -20), (side + 7, -5)], thick);
            }
        }
        Mood::Trouble => {
            bend([(-13, 23), (0, 9), (13, 23)], thick);
            bend([(-24, -17), (-17, -22), (-9, -25)], closed);
            bend([(24, -17), (17, -22), (9, -25)], closed);
        }
    }
    let eye = (5 * PX / 2, 7 * PX / 2);
    match mood {
        Mood::Awake | Mood::Trouble => {
            for side in [-14, 14] {
                picture.oval(at(side, -6), eye, 0, INK);
            }
        }
        Mood::Waking => picture.oval(at(15, -5), eye, 0, INK),
        Mood::Thrifty => {
            for side in [-15, 15] {
                let lid = at(side, -5);
                picture.oval(lid, (4 * PX, 4 * PX), lid.1, INK);
                picture.line(&[at(side - 9, -5), at(side + 9, -5)], 2 * PX, INK);
            }
        }
        Mood::WindingDown => picture.oval(at(0, 13), (6 * PX, 8 * PX), 0, INK),
        Mood::Posted => picture.oval(at(0, 6), (10 * PX, 11 * PX), at(0, 6).1, INK),
        Mood::Asleep => {}
    }

    match mood {
        Mood::Asleep => {
            picture.text((49, 13), SMALL, "z", PAPER);
            picture.text((54, 1), LARGE, "z", PAPER);
        }
        Mood::Posted => {
            for (x, y, size) in [(7, 9, 4), (61, 9, 4), (7, 71, 4), (61, 71, 4)] {
                let (x, y, size) = (x * PX, y * PX, size * PX);
                picture.line(&[(x - size, y), (x + size, y)], 3 * PX / 2, PAPER);
                picture.line(&[(x, y - size), (x, y + size)], 3 * PX / 2, PAPER);
            }
        }
        Mood::Trouble => {
            // A drop, for its worry.
            let drop = (58 * PX, 13 * PX);
            picture.oval(drop, (3 * PX, 3 * PX), 0, PAPER);
            let tip = [(drop.0, drop.1 - 6 * PX), (drop.0, drop.1 - PX)];
            picture.line(&tip, 2 * PX, PAPER);
        }
        _ => {}
    }
}

/// Where what is beside the sun begins and ends, in pixels.
const LEFT: i32 = 69;
const RIGHT: i32 = WIDTH - 2;
const TOP: i32 = 4;
const BOTTOM: i32 = HEIGHT - 4;

/// How far it is from one letter to the next, and from one line to the next, where letters are as
/// they are written down below.
const WIDE: i32 = 6;
const HIGH: i32 = 9;

/// How many times as wide and as high as that letters are.
type Size = (i32, i32);

const LARGE: Size = (2, 2);
const HIGH_ONLY: Size = (1, 2);
const SMALL: Size = (1, 1);

fn beside_it(picture: &mut Picture, look: &Look) {
    let mut bottom = BOTTOM;
    if let Some(percent) = look.battery {
        let percent = i32::from(percent.min(100));
        let (top, wide) = (bottom - 9, 56);
        let corners = |by: i32| {
            let (left, right) = ((LEFT + by) * PX, (LEFT + wide - by) * PX - 1);
            ((left, (top + by) * PX), (right, (bottom - by) * PX - 1))
        };
        let all = |_: Place| true;
        let ((from, to), (inner, inner_to)) = (corners(0), corners(1));
        picture.fill(from, to, PAPER, all);
        picture.fill(inner, inner_to, INK, all);
        let nub = ((LEFT + wide) * PX, (top + 3) * PX);
        picture.fill(nub, (nub.0 + 2 * PX - 1, nub.1 + 3 * PX - 1), PAPER, all);
        // Never quite empty, so that it is seen to be a battery.
        let ((left, top_in), (right, bottom_in)) = corners(2);
        let full = left + ((right + 1 - left) * percent / 100).max(PX) - 1;
        picture.fill((left, top_in), (full, bottom_in), YELLOW, all);
        let beside = (LEFT + wide + 5, top + 1);
        picture.text(beside, SMALL, &format!("{percent}%"), PAPER);
        bottom = top - 5;
    }
    let text = |picture: &mut Picture, (size, lines): (Size, Vec<String>), top: i32, colour| {
        for (n, line) in (0..).zip(&lines) {
            picture.text((LEFT, top + n * size.1 * HIGH), size, line, colour);
        }
    };
    if look.name.is_empty() {
        // The words alone, in the middle.
        let fitted = fit(&look.words, bottom - TOP);
        let top = TOP + (bottom - TOP - height(&fitted)) / 2;
        text(picture, fitted, top, PAPER);
        return;
    }
    // They stay on one line if they can, and the name has the rest.
    let words = fit(&look.words, 2 * HIGH);
    let top = bottom - height(&words);
    text(picture, words, top, YELLOW);
    text(picture, fit(&look.name, top - 5 - TOP), TOP, PAPER);
}

/// How high some lines of text of this size are. Of the last one the tails are left out.
fn height((size, lines): &(Size, Vec<String>)) -> i32 {
    size.1 * (HIGH * i32::try_from(lines.len()).unwrap_or(0) - 2)
}

/// Breaks a text into lines that are no higher than this together, and says how large its letters
/// can be: as large as there is room for all of it, and if there is none, small with its end cut.
fn fit(text: &str, high: i32) -> (Size, Vec<String>) {
    let lines = |size: Size| usize::try_from((high / size.1 + 2) / HIGH).unwrap_or(0);
    let wide = |size: Size| {
        let room = (RIGHT - LEFT + size.0) / (size.0 * WIDE);
        usize::try_from(room).unwrap_or(0)
    };
    for size in [LARGE, HIGH_ONLY] {
        if let Some(all) = broken(text, wide(size), false).filter(|all| all.len() <= lines(size)) {
            return (size, all);
        }
    }
    let mut all = broken(text, wide(SMALL), true).unwrap_or_default();
    let most = lines(SMALL).max(1);
    if all.len() > most {
        all.truncate(most);
        if let Some(last) = all.last_mut() {
            last.truncate(wide(SMALL) - 2);
            last.push_str("..");
        }
    }
    (SMALL, all)
}

/// Breaks a text into lines of at most so many letters: at a space, or before a dot. A piece that
/// is longer is broken anywhere if `anywhere`, and else there is no way.
fn broken(text: &str, wide: usize, anywhere: bool) -> Option<Vec<String>> {
    let mut lines: Vec<String> = Vec::new();
    let text: String = text.chars().filter_map(plainer).collect();
    for word in text.split_whitespace() {
        let mut starts = true;
        let mut rest = word;
        while !rest.is_empty() {
            let dot = rest[1..].find('.').map_or(rest.len(), |at| at + 1);
            let (piece, after) = rest.split_at(if dot > wide && anywhere { wide } else { dot });
            if piece.len() > wide {
                return None;
            }
            let space = usize::from(starts);
            match lines.last_mut() {
                Some(line) if line.len() + space + piece.len() <= wide => {
                    line.push_str(&" "[..space]);
                    line.push_str(piece);
                }
                _ => lines.push(piece.to_owned()),
            }
            (starts, rest) = (false, after);
        }
    }
    Some(lines)
}

/// What stands for a sign that is not in the font, and is like none that is.
const UNKNOWN: char = '?';

/// The letters of Latin-1, from U+00C0 on, without what is above, below and through them.
const LATIN: &[u8; 64] = b"AAAAAAACEEEEIIIIDNOOOOOxOUUUUYTsaaaaaaaceeeeiiiidnooooo/ouuuuyty";

/// A sign as the font has it: names of networks have letters with marks, and the quotes that a
/// phone makes round. A mark that comes after its letter is left out.
fn plainer(sign: char) -> Option<char> {
    Some(match sign {
        ' '..='~' => sign,
        '\u{2018}' | '\u{2019}' => '\'',
        '\u{201c}' | '\u{201d}' => '"',
        '\u{300}'..='\u{36f}' => return None,
        '\u{c0}'..='\u{ff}' => {
            let at = u32::from(sign) - 0xc0;
            let letter = usize::try_from(at).ok().and_then(|at| LATIN.get(at));
            letter.map_or(UNKNOWN, |letter| char::from(*letter))
        }
        _ => UNKNOWN,
    })
}

/// How a sign is drawn: its rows from the top, and in each of them five bits from the left.
fn drawn(sign: char) -> [u8; 8] {
    let known = |sign: char| {
        let at = u32::from(sign).checked_sub(u32::from(' '))?;
        FONT.get(usize::try_from(at).ok()?).copied()
    };
    known(sign).or(known(UNKNOWN)).unwrap_or_default()
}

/// The signs of ASCII from the space on, drawn for this program. The last row is for tails.
#[rustfmt::skip]
const FONT: [[u8; 8]; 95] = [
    [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000], // a space
    [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00000, 0b00100, 0b00000], // !
    [0b01010, 0b01010, 0b01010, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000], // "
    [0b01010, 0b01010, 0b11111, 0b01010, 0b11111, 0b01010, 0b01010, 0b00000], // #
    [0b00100, 0b01111, 0b10100, 0b01110, 0b00101, 0b11110, 0b00100, 0b00000], // $
    [0b11001, 0b11001, 0b00010, 0b00100, 0b01000, 0b10011, 0b10011, 0b00000], // %
    [0b01100, 0b10010, 0b10010, 0b01100, 0b10101, 0b10010, 0b01101, 0b00000], // &
    [0b00100, 0b00100, 0b01000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000], // '
    [0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0b00100, 0b00010, 0b00000], // (
    [0b01000, 0b00100, 0b00010, 0b00010, 0b00010, 0b00100, 0b01000, 0b00000], // )
    [0b00000, 0b00100, 0b10101, 0b01110, 0b10101, 0b00100, 0b00000, 0b00000], // *
    [0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000, 0b00000], // +
    [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00110, 0b00100, 0b01000], // ,
    [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000, 0b00000], // -
    [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100, 0b00000], // .
    [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000, 0b00000], // /
    [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110, 0b00000], // 0
    [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110, 0b00000], // 1
    [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111, 0b00000], // 2
    [0b01110, 0b10001, 0b00001, 0b00110, 0b00001, 0b10001, 0b01110, 0b00000], // 3
    [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010, 0b00000], // 4
    [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110, 0b00000], // 5
    [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110, 0b00000], // 6
    [0b11111, 0b00001, 0b00010, 0b00010, 0b00100, 0b00100, 0b00100, 0b00000], // 7
    [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110, 0b00000], // 8
    [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100, 0b00000], // 9
    [0b00000, 0b01100, 0b01100, 0b00000, 0b01100, 0b01100, 0b00000, 0b00000], // :
    [0b00000, 0b01100, 0b01100, 0b00000, 0b01100, 0b01100, 0b00100, 0b01000], // ;
    [0b00010, 0b00100, 0b01000, 0b10000, 0b01000, 0b00100, 0b00010, 0b00000], // <
    [0b00000, 0b00000, 0b11111, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000], // =
    [0b01000, 0b00100, 0b00010, 0b00001, 0b00010, 0b00100, 0b01000, 0b00000], // >
    [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b00000, 0b00100, 0b00000], // ?
    [0b01110, 0b10001, 0b10111, 0b10101, 0b10111, 0b10000, 0b01111, 0b00000], // @
    [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001, 0b00000], // A
    [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110, 0b00000], // B
    [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110, 0b00000], // C
    [0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110, 0b00000], // D
    [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111, 0b00000], // E
    [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000, 0b00000], // F
    [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01111, 0b00000], // G
    [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001, 0b00000], // H
    [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110, 0b00000], // I
    [0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100, 0b00000], // J
    [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001, 0b00000], // K
    [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111, 0b00000], // L
    [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001, 0b00000], // M
    [0b10001, 0b11001, 0b10101, 0b10101, 0b10011, 0b10001, 0b10001, 0b00000], // N
    [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110, 0b00000], // O
    [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000, 0b00000], // P
    [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101, 0b00000], // Q
    [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001, 0b00000], // R
    [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110, 0b00000], // S
    [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00000], // T
    [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110, 0b00000], // U
    [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100, 0b00000], // V
    [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001, 0b00000], // W
    [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001, 0b00000], // X
    [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100, 0b00000], // Y
    [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111, 0b00000], // Z
    [0b01110, 0b01000, 0b01000, 0b01000, 0b01000, 0b01000, 0b01110, 0b00000], // [
    [0b10000, 0b01000, 0b01000, 0b00100, 0b00010, 0b00010, 0b00001, 0b00000], // \
    [0b01110, 0b00010, 0b00010, 0b00010, 0b00010, 0b00010, 0b01110, 0b00000], // ]
    [0b00100, 0b01010, 0b10001, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000], // ^
    [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b11111], // _
    [0b01000, 0b00100, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000], // `
    [0b00000, 0b00000, 0b01110, 0b00001, 0b01111, 0b10001, 0b01111, 0b00000], // a
    [0b10000, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b11110, 0b00000], // b
    [0b00000, 0b00000, 0b01110, 0b10001, 0b10000, 0b10001, 0b01110, 0b00000], // c
    [0b00001, 0b00001, 0b01111, 0b10001, 0b10001, 0b10001, 0b01111, 0b00000], // d
    [0b00000, 0b00000, 0b01110, 0b10001, 0b11111, 0b10000, 0b01110, 0b00000], // e
    [0b00110, 0b01001, 0b01000, 0b11100, 0b01000, 0b01000, 0b01000, 0b00000], // f
    [0b00000, 0b00000, 0b01111, 0b10001, 0b10001, 0b01111, 0b00001, 0b01110], // g
    [0b10000, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b00000], // h
    [0b00100, 0b00000, 0b01100, 0b00100, 0b00100, 0b00100, 0b01110, 0b00000], // i
    [0b00010, 0b00000, 0b00110, 0b00010, 0b00010, 0b00010, 0b00010, 0b01100], // j
    [0b10000, 0b10000, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b00000], // k
    [0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110, 0b00000], // l
    [0b00000, 0b00000, 0b11010, 0b10101, 0b10101, 0b10101, 0b10101, 0b00000], // m
    [0b00000, 0b00000, 0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b00000], // n
    [0b00000, 0b00000, 0b01110, 0b10001, 0b10001, 0b10001, 0b01110, 0b00000], // o
    [0b00000, 0b00000, 0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000], // p
    [0b00000, 0b00000, 0b01111, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001], // q
    [0b00000, 0b00000, 0b10110, 0b11001, 0b10000, 0b10000, 0b10000, 0b00000], // r
    [0b00000, 0b00000, 0b01111, 0b10000, 0b01110, 0b00001, 0b11110, 0b00000], // s
    [0b01000, 0b01000, 0b11100, 0b01000, 0b01000, 0b01001, 0b00110, 0b00000], // t
    [0b00000, 0b00000, 0b10001, 0b10001, 0b10001, 0b10001, 0b01111, 0b00000], // u
    [0b00000, 0b00000, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100, 0b00000], // v
    [0b00000, 0b00000, 0b10001, 0b10101, 0b10101, 0b10101, 0b01010, 0b00000], // w
    [0b00000, 0b00000, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b00000], // x
    [0b00000, 0b00000, 0b10001, 0b10001, 0b10001, 0b01111, 0b00001, 0b01110], // y
    [0b00000, 0b00000, 0b11111, 0b00010, 0b00100, 0b01000, 0b11111, 0b00000], // z
    [0b00010, 0b00100, 0b00100, 0b01000, 0b00100, 0b00100, 0b00010, 0b00000], // {
    [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00000], // |
    [0b01000, 0b00100, 0b00100, 0b00010, 0b00100, 0b00100, 0b01000, 0b00000], // }
    [0b00000, 0b00000, 0b01000, 0b10101, 0b00010, 0b00000, 0b00000, 0b00000], // ~
];

#[cfg(test)]
mod tests {
    use super::*;

    const MOODS: [Mood; 7] = [
        Mood::Awake,
        Mood::Thrifty,
        Mood::WindingDown,
        Mood::Asleep,
        Mood::Waking,
        Mood::Posted,
        Mood::Trouble,
    ];

    fn look(mood: Mood, name: &str, words: &str, battery: Option<u8>) -> Look {
        Look {
            mood,
            name: name.to_owned(),
            words: words.to_owned(),
            battery,
        }
    }

    /// The part of the picture from one column to before another, as pixels.
    fn part(picture: &Picture, from: usize, to: usize) -> Vec<u16> {
        let wide = usize::try_from(WIDTH).unwrap();
        let rows = picture.bytes().chunks(2 * wide);
        let pixel = |two: &[u8]| u16::from_be_bytes([two[0], two[1]]);
        rows.flat_map(|row| row[2 * from..2 * to].chunks(2).map(pixel))
            .collect()
    }

    fn left() -> usize {
        usize::try_from(LEFT).unwrap()
    }

    #[test]
    fn every_mood_is_another_picture_and_none_is_cut_off() {
        let suns: Vec<_> = MOODS
            .iter()
            .map(|&mood| {
                let picture = draw(&look(mood, "", "", None));
                assert_eq!(picture.bytes().len(), 160 * 80 * 2);
                assert!(!picture.beside, "{mood:?} is drawn beside the picture");
                let words = part(&picture, left(), 160);
                assert!(words.iter().all(|&pixel| pixel == INK), "{mood:?} is wide");
                part(&picture, 0, left())
            })
            .collect();
        for (n, sun) in suns.iter().enumerate() {
            assert!(sun.contains(&YELLOW), "{:?} has no sun", MOODS[n]);
            for (other, that) in suns.iter().enumerate().skip(n + 1) {
                let differ = sun.iter().zip(that).filter(|(a, b)| a != b).count();
                let two = (MOODS[n], MOODS[other]);
                assert!(differ > 100, "{two:?} differ in {differ} pixels");
            }
        }
    }

    /// All kinds of names are drawn beside the sun, and nothing over another or over the edge.
    #[test]
    fn names_short_and_long_stay_in_their_place() {
        let long = format!("{}.{}.example.com", "a".repeat(63), "m".repeat(63));
        let names = [
            "a.b",
            "fern.test",
            "alice.example.com",
            "gypsy.quay.bsky.social",
            "a-name-without-end-that-goes-on.example",
            &long,
            "x.y.z.w.v.u.t.s.r.q.p.o.n.m.l.k.j.i.h.g.f.e.d.c.b.a",
            "......",
            "\u{2600}.example",
        ];
        for name in names {
            for words in ["awake", "winding down", "just posted"] {
                for battery in [None, Some(0), Some(7), Some(100), Some(255)] {
                    let what = look(Mood::Awake, name, words, battery);
                    let picture = draw(&what);
                    assert!(!picture.beside, "{what:?} is drawn beside the picture");
                    let sun = part(&draw(&look(Mood::Awake, "", "", None)), 0, left());
                    assert_eq!(part(&picture, 0, left()), sun, "{what:?} is over the sun");
                    // With no name the rest is where it was: nothing was drawn over another.
                    let bare = part(&draw(&look(Mood::Awake, " ", words, battery)), left(), 160);
                    let all = part(&picture, left(), 160);
                    let lost = bare.iter().zip(&all).filter(|(b, a)| **b != INK && a != b);
                    assert_eq!(lost.count(), 0, "{what:?}: the name is over something");
                    assert_ne!(bare, all, "{what:?}: there is no name");
                }
            }
        }
    }

    #[test]
    fn a_name_is_large_if_it_can_be_and_else_small_and_else_cut() {
        let lines = |text: &str, high: i32| {
            let (size, lines) = fit(text, high);
            (size, lines.join("|"))
        };
        assert_eq!(lines("fern.test", 50), (LARGE, "fern|.test".to_owned()));
        assert_eq!(lines("a.b.c", 50), (LARGE, "a.b.c".to_owned()));
        assert_eq!(
            lines("alice.bsky.social", 52),
            (LARGE, "alice|.bsky|.social".to_owned())
        );
        // No room for three large lines.
        assert_eq!(
            lines("alice.bsky.social", 34),
            (HIGH_ONLY, "alice.bsky|.social".to_owned())
        );
        // A piece that is as long as a line, and one that is longer.
        assert_eq!(
            lines("fifteen-letters.example", 50),
            (HIGH_ONLY, "fifteen-letters|.example".to_owned())
        );
        assert_eq!(
            lines("sixteen-letters-.example", 50),
            (SMALL, "sixteen-letters|-.example".to_owned())
        );
        let cut = lines(&"a".repeat(200), 34).1;
        assert_eq!(cut.split('|').count(), 4);
        assert!(cut.ends_with(".."), "{cut}");
        assert_eq!(lines("the clock is not known", 72).0, LARGE);
        assert_eq!(lines("winding down", 2 * HIGH).0, HIGH_ONLY);
        // What is said while a board makes its account.
        for words in [
            "pds.example.com does not lead here yet",
            "alice.example.com is somebody's already",
            "the directory does not answer",
            "the directory refuses the account",
            "account made: its password is on the card",
            "account made: take the keys off the card",
            "no account yet: take the old keys off the card",
            "no account yet: the clock is ahead",
            "no account: it was begun for alice.example.com",
            "no account: one was begun on a computer",
            "no store on the card, but taken",
            "no store on the card, but solar.db-wal",
            "no store on the card, but account-keys.txt",
            "the setting is written new_account",
        ] {
            assert_eq!(lines(words, 72).0, HIGH_ONLY, "{words}");
        }
        for words in ["checking names", "making keys", "publishing"] {
            assert_ne!(lines(words, 2 * HIGH).0, SMALL, "{words}");
        }
        assert_eq!(lines("", 50), (LARGE, String::new()));
        // Names of networks have more signs than the font.
        for (name, is) in [
            ("K\u{fc}che", "Kuche"),
            ("Ku\u{308}che", "Kuche"),
            ("Anna\u{2019}s \u{c0}\u{df}\u{e0}\u{ff}", "Anna's|Asay"),
            ("\u{201c}\u{d7}\u{f7}\u{201d} \u{2600}", "\"x/\" ?"),
        ] {
            assert_eq!(lines(name, 50).1, is);
        }
    }

    #[test]
    fn trouble_is_shown_whole_or_cut_and_never_beside_the_picture() {
        let long = "the settings do not say `hostname`, and many other things as well ".repeat(9);
        for words in ["no Wi-Fi", "no card", "\u{2600}\n\t\u{7f}", "", &long] {
            for battery in [None, Some(50)] {
                let picture = draw(&look(Mood::Trouble, "", words, battery));
                assert!(!picture.beside, "{words:?} is drawn beside the picture");
            }
        }
    }

    #[test]
    fn what_is_said_of_the_tunnel_is_shown_whole() {
        for words in crate::tunnel::WORDS {
            let (size, lines) = fit(words, BOTTOM - TOP);
            assert_eq!(lines.concat().replace(' ', ""), words.replace(' ', ""));
            assert!(
                words.len() > 40 || size == HIGH_ONLY || size == LARGE,
                "{words}"
            );
        }
    }

    #[test]
    fn the_battery_shows_how_full_it_is() {
        let yellow = |percent| {
            let picture = draw(&look(Mood::Awake, "a.b", "", Some(percent)));
            let beside = part(&picture, left(), 160);
            beside.iter().filter(|&&pixel| pixel == YELLOW).count()
        };
        let all: Vec<_> = [0, 25, 50, 75, 100].map(yellow).into();
        assert!(all.is_sorted_by(|a, b| a < b), "{all:?}");
        assert_eq!(yellow(100), yellow(200));
        assert_eq!(yellow(100), 52 * 5);
    }

    #[test]
    fn every_sign_is_drawn_and_each_as_another() {
        let mut all: Vec<_> = ('!'..='~').map(drawn).collect();
        assert!(all.iter().all(|sign| sign.iter().any(|&row| row != 0)));
        assert!(all.iter().flatten().all(|&row| row < 32));
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), 94);
        assert_eq!(drawn('\u{2600}'), drawn('?'));
    }
}
