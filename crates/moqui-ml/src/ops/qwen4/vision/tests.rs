/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

use std::sync::Arc;

use super::{check_spans, EncodedImage, ImageSpan};
use crate::ops::qwen4::{Layout, Placed};
use crate::tensor::{DType, Device, Tensor};

const IMAGE: u32 = 9;

fn image(rows: usize, cols: usize) -> Arc<EncodedImage> {
    let embeds = Tensor::zeros((rows * cols, 4), DType::F32, &Device::Cpu).unwrap();
    Arc::new(EncodedImage::new([0; 32], (rows, cols), embeds).unwrap())
}

fn span(start: usize, image: &Arc<EncodedImage>) -> ImageSpan {
    let image = Arc::clone(image);
    ImageSpan { start, image }
}

#[test]
fn an_image_has_a_row_for_each_token_of_its_grid() {
    let embeds = Tensor::zeros((6, 4), DType::F32, &Device::Cpu).unwrap();
    assert_eq!(EncodedImage::new([0; 32], (2, 3), embeds.clone()).unwrap().tokens(), 6);
    assert!(EncodedImage::new([0; 32], (2, 2), embeds.clone()).is_err());
    assert!(EncodedImage::new([0; 32], (usize::MAX, 2), embeds).is_err());
}

#[test]
fn spans_cover_the_prompts_image_tokens_and_nothing_else() {
    let (a, b) = (image(1, 2), image(2, 2));
    let ids = [1, IMAGE, IMAGE, 2, 3, IMAGE, IMAGE, IMAGE, IMAGE, 4];
    let ok = |spans: &[ImageSpan]| check_spans(&ids, spans, IMAGE).is_ok();
    assert!(ok(&[span(1, &a), span(5, &b)]));
    assert!(check_spans(&[1, 2, 3], &[], IMAGE).is_ok());

    assert!(!ok(&[]), "image tokens with no image");
    assert!(!ok(&[span(1, &a)]), "the second image's tokens with no image");
    assert!(!ok(&[span(5, &b)]), "the first image's tokens with no image");
    assert!(!ok(&[span(1, &a), span(5, &a)]), "an image smaller than its tokens");
    assert!(!ok(&[span(1, &b), span(5, &b)]), "an image larger than its tokens");
    assert!(!ok(&[span(0, &a), span(5, &b)]), "an image a token early");
    assert!(!ok(&[span(5, &b), span(1, &a)]), "images out of order");
    assert!(!ok(&[span(1, &a), span(7, &b)]), "an image past the prompt's end");
    assert!(!ok(&[span(1, &a), span(usize::MAX, &b)]), "a start that overflows");
    // two images back to back are told apart by their spans
    assert!(check_spans(&[IMAGE; 4], &[span(0, &a), span(2, &a)], IMAGE).is_ok());
    assert!(check_spans(&[IMAGE; 4], &[span(0, &b), span(2, &a)], IMAGE).is_err());
}

/// Tokens between the image tokens of a picture that is laid out by its positions are its own marks.
#[test]
fn a_placed_picture_has_image_tokens_where_its_embeddings_are() {
    let placed = Placed::new(vec![[0; 3]; 5], 3, vec![1..2, 3..4]).unwrap();
    let embeds = Tensor::zeros((2, 4), DType::F32, &Device::Cpu).unwrap();
    let image = EncodedImage::laid_out([0; 32], Layout::Placed(Arc::new(placed)), embeds.clone()).unwrap();
    let spans = [span(1, &Arc::new(image))];
    let ok = |ids: &[u32]| check_spans(ids, &spans, IMAGE).is_ok();
    assert!(ok(&[1, 5, IMAGE, 6, IMAGE, 7, 2]));
    assert!(
        !ok(&[1, IMAGE, IMAGE, 6, IMAGE, 7, 2]),
        "an image token before the first"
    );
    assert!(!ok(&[1, 5, IMAGE, IMAGE, IMAGE, 7, 2]), "one between them");
    assert!(!ok(&[1, 5, IMAGE, 6, IMAGE, IMAGE, 2]), "one after the last");
    assert!(!ok(&[1, 5, IMAGE, 6, 6, 7, 2]), "a mark for an image token");
    let five = Layout::Grid(1, 5);
    assert!(EncodedImage::laid_out([0; 32], five, embeds).is_err());
}
